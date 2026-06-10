//! Port of `include/kiid.h` + `common/kiid.cpp`.
//!
//! UUIDv4-backed object identifiers with legacy 8-hex-digit timestamp
//! compatibility, plus `KIID_PATH` (a `/`-separated path of KIIDs).

use std::cell::Cell;
use std::fmt;

use uuid::Uuid;

/// `timestamp_t` from `include/kiid.h`: historically the creation timestamp
/// of an object, used as its unique id in legacy file formats.
pub type Timestamp = u32;

thread_local! {
    // C++: `static thread_local bool g_createNilUuids = false;`
    static CREATE_NIL_UUIDS: Cell<bool> = const { Cell::new(false) };

    // C++ keeps a thread-local seeded boost::mt19937 for `KIID::SeedGenerator()`.
    // We do not port the mt19937 itself (the exact byte stream is not part of
    // the observable file-format semantics); we keep the *semantics*: after
    // seeding, KIID generation is deterministic and reproducible per thread.
    static SEEDED_STATE: Cell<Option<u64>> = const { Cell::new(None) };
}

/// splitmix64 step: a small, well-distributed deterministic PRNG used only
/// when the generator has been explicitly seeded (QA/test semantics of
/// `KIID::SeedGenerator`).
fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Equivalent of the C++ `randomGenerator()`: random v4 UUID, or a
/// deterministic one if `Kiid::seed_generator` was called on this thread.
fn random_uuid() -> Uuid {
    SEEDED_STATE.with(|s| match s.get() {
        Some(mut state) => {
            let mut bytes = [0u8; 16];
            bytes[..8].copy_from_slice(&splitmix64(&mut state).to_le_bytes());
            bytes[8..].copy_from_slice(&splitmix64(&mut state).to_le_bytes());
            s.set(Some(state));
            // Sets the version-4 / RFC-4122-variant bits exactly like
            // boost::uuids::basic_random_generator does.
            uuid::Builder::from_random_bytes(bytes).into_uuid()
        }
        None => Uuid::new_v4(),
    })
}

/// Port of the C++ `KIID` class.
///
/// Ordering / equality are byte-lexicographic on the underlying UUID, which
/// matches `boost::uuids::uuid` comparison operators.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Kiid(Uuid);

impl Kiid {
    /// C++ `KIID()`: a fresh random UUID, unless nil-generation has been
    /// enabled with [`Kiid::create_nil_uuids`].
    pub fn new() -> Self {
        if CREATE_NIL_UUIDS.with(Cell::get) {
            Kiid(Uuid::nil())
        } else {
            Kiid(random_uuid())
        }
    }

    /// C++ `KIID( int null )` / `niluuid`: the nil UUID.
    pub const fn nil() -> Self {
        Kiid(Uuid::nil())
    }

    /// C++ `KIID( timestamp_t aTimestamp )`.
    ///
    /// NOTE(kicad parity): the C++ constructor leaves bytes 0..12 of the
    /// boost uuid *uninitialized* (the aggregate is not value-initialized).
    /// In practice they are zero in every observed use, and the string-parse
    /// path zero-initializes; we use zeros.
    pub const fn from_timestamp(ts: Timestamp) -> Self {
        let mut data = [0u8; 16];
        data[12] = (ts >> 24) as u8;
        data[13] = (ts >> 16) as u8;
        data[14] = (ts >> 8) as u8;
        data[15] = ts as u8;
        Kiid(Uuid::from_bytes(data))
    }

    /// C++ `KIID( const std::string& )`.
    ///
    /// - A non-empty string of at most 8 hex digits is treated as a legacy
    ///   timestamp and stored in the last 4 octets.
    /// - Otherwise the string is parsed as a UUID; on failure a *new random*
    ///   UUID is assigned (this mirrors the C++ catch-all fallback, so this
    ///   constructor never fails).
    pub fn from_string(s: &str) -> Self {
        let bytes = s.as_bytes();

        if !bytes.is_empty() && bytes.len() <= 8 && bytes.iter().all(u8::is_ascii_hexdigit) {
            // A legacy-timestamp-based UUID has only the last 4 octets filled
            // in. Convert them individually to avoid endianness issues
            // (mirrors the C++ substr arithmetic exactly, including the
            // short-string clamping).
            let mut data = [0u8; 16];
            let len = bytes.len() as i32;

            for i in 0..4i32 {
                let start = len - 8 + i * 2;
                let end = start + 2;

                let cstart = start.max(0);
                let sublen = (end - cstart).max(0);

                let octet = &s[cstart as usize..(cstart + sublen) as usize];
                // strtol("") == 0 in C++; from_str_radix errors on "" -> 0.
                data[(i + 12) as usize] = u8::from_str_radix(octet, 16).unwrap_or(0);
            }

            Kiid(Uuid::from_bytes(data))
        } else {
            match Uuid::try_parse(s) {
                Ok(u) => Kiid(u),
                // Failed to parse string representation; best we can do is
                // assign a new random one (C++ parity).
                Err(_) => Kiid(random_uuid()),
            }
        }
    }

    /// C++ `Clone()`.
    pub fn clone_from_kiid(&mut self, other: &Kiid) {
        self.0 = other.0;
    }

    /// C++ `IsLegacyTimestamp()`: true when octets 8..12 are all zero.
    pub fn is_legacy_timestamp(&self) -> bool {
        let d = self.0.as_bytes();
        d[8] == 0 && d[9] == 0 && d[10] == 0 && d[11] == 0
    }

    /// C++ `AsLegacyTimestamp()`: big-endian value of the last 4 octets.
    pub fn as_legacy_timestamp(&self) -> Timestamp {
        let d = self.0.as_bytes();
        (u32::from(d[12]) << 24) | (u32::from(d[13]) << 16) | (u32::from(d[14]) << 8)
            | u32::from(d[15])
    }

    /// C++ `AsString()` / `AsStdString()`: lowercase hyphenated form, exactly
    /// what `boost::uuids::to_string` produces.
    pub fn as_string(&self) -> String {
        self.0.hyphenated().to_string()
    }

    /// C++ `AsLegacyTimestampString()`: `wxString::Format( "%8.8lX", ... )`.
    pub fn as_legacy_timestamp_string(&self) -> String {
        format!("{:08X}", self.as_legacy_timestamp())
    }

    /// C++ `SniffTest()`: true if the string has the correct shape to be a
    /// KIID (same length as a formatted nil uuid; only hex digits and '-').
    pub fn sniff_test(candidate: &str) -> bool {
        const NIL_LEN: usize = 36; // "00000000-0000-0000-0000-000000000000".len()

        if candidate.chars().count() != NIL_LEN {
            return false;
        }

        candidate
            .chars()
            .all(|c| c.is_ascii_hexdigit() || c == '-')
    }

    /// C++ `CreateNilUuids()`: performance switch making `Kiid::new` return
    /// nil ids. Thread-local, like the C++ (which documents itself as a
    /// global but uses `thread_local`).
    pub fn create_nil_uuids(nil: bool) {
        CREATE_NIL_UUIDS.with(|c| c.set(nil));
    }

    /// C++ `SeedGenerator()`: re-initialize the (thread-local) UUID generator
    /// with a given seed, for tests/QA. After this call the sequence of
    /// generated KIIDs on this thread is deterministic.
    pub fn seed_generator(seed: u32) {
        SEEDED_STATE.with(|s| s.set(Some(u64::from(seed))));
    }

    /// C++ `ConvertTimestampToUuid()`: replace a legacy-timestamp id with a
    /// fresh random UUID; no-op for real UUIDs.
    pub fn convert_timestamp_to_uuid(&mut self) {
        if !self.is_legacy_timestamp() {
            return;
        }

        self.0 = random_uuid();
    }

    /// C++ `Increment()`: deterministic replacement for a duplicate ID
    /// (big-endian increment with carry; destroys uniform distribution).
    pub fn increment(&mut self) {
        let mut bytes = *self.0.as_bytes();

        for i in (0..16).rev() {
            bytes[i] = bytes[i].wrapping_add(1);

            if bytes[i] != 0 {
                break;
            }
        }

        self.0 = Uuid::from_bytes(bytes);
    }

    /// C++ `Combine()`: deterministic KIID from two inputs by XORing the
    /// underlying UUIDs (used for derived objects such as teardrops).
    pub fn combine(first: &Kiid, second: &Kiid) -> Kiid {
        let a = first.0.as_bytes();
        let b = second.0.as_bytes();
        let mut out = [0u8; 16];

        for i in 0..16 {
            out[i] = a[i] ^ b[i];
        }

        Kiid(Uuid::from_bytes(out))
    }

    /// Access to the wrapped uuid (no C++ equivalent; convenience).
    pub const fn as_uuid(&self) -> &Uuid {
        &self.0
    }
}

impl Default for Kiid {
    /// Matches the C++ default constructor (random unless nil mode is on).
    fn default() -> Self {
        Kiid::new()
    }
}

impl From<Uuid> for Kiid {
    fn from(u: Uuid) -> Self {
        Kiid(u)
    }
}

impl From<&str> for Kiid {
    fn from(s: &str) -> Self {
        Kiid::from_string(s)
    }
}

impl fmt::Display for Kiid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.hyphenated())
    }
}

impl fmt::Debug for Kiid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Kiid({})", self.0.hyphenated())
    }
}

// C++ `to_json` serializes as the hyphenated string; `from_json` parses with
// the KIID string constructor (never fails).
impl serde::Serialize for Kiid {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.as_string())
    }
}

impl<'de> serde::Deserialize<'de> for Kiid {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(Kiid::from_string(&s))
    }
}

/// C++ `niluuid` global / `NilUuid()`.
pub const NIL_UUID: Kiid = Kiid::nil();

/// Port of the C++ `KIID_PATH` class (`std::vector<KIID>` with helpers).
#[derive(Clone, Default, PartialEq, Eq, Hash, Debug)]
pub struct KiidPath(pub Vec<Kiid>);

impl KiidPath {
    pub const fn new() -> Self {
        KiidPath(Vec::new())
    }

    /// C++ `KIID_PATH( const wxString& )`: split on '/', skipping empty
    /// segments; each segment parsed with the KIID string constructor.
    pub fn from_string(s: &str) -> Self {
        KiidPath(
            s.split('/')
                .filter(|seg| !seg.is_empty())
                .map(Kiid::from_string)
                .collect(),
        )
    }

    /// C++ `MakeRelativeTo()`: strip `path` off the front of `self`. Returns
    /// false (and leaves `self` unchanged) if `self` does not start with
    /// `path`.
    pub fn make_relative_to(&mut self, path: &KiidPath) -> bool {
        if path.0.len() > self.0.len() {
            return false; // this path is not contained within aPath
        }

        for i in 0..path.0.len() {
            if self.0[i] != path.0[i] {
                return false; // this path is not contained within aPath
            }
        }

        self.0.drain(..path.0.len());
        true
    }

    /// C++ `EndsWith()`: true if this path ends with `path` (compared from
    /// the last element backwards).
    pub fn ends_with(&self, path: &KiidPath) -> bool {
        if path.0.len() > self.0.len() {
            return false; // this path can not end aPath
        }

        self.0
            .iter()
            .rev()
            .zip(path.0.iter().rev())
            .all(|(a, b)| a == b)
    }

    /// C++ `AsString()`: every element prefixed with '/'.
    pub fn as_string(&self) -> String {
        let mut path = String::new();

        for step in &self.0 {
            path.push('/');
            path.push_str(&step.as_string());
        }

        path
    }
}

impl fmt::Display for KiidPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_string())
    }
}

// C++ operator< / operator>: shorter paths sort first when sizes differ,
// otherwise element-wise comparison.
impl PartialOrd for KiidPath {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for KiidPath {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        if self.0.len() != other.0.len() {
            return self.0.len().cmp(&other.0.len());
        }

        self.0.cmp(&other.0)
    }
}

impl std::ops::Deref for KiidPath {
    type Target = Vec<Kiid>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for KiidPath {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

// C++ operator+= / operator+.
impl std::ops::AddAssign<&KiidPath> for KiidPath {
    fn add_assign(&mut self, rhs: &KiidPath) {
        self.0.extend_from_slice(&rhs.0);
    }
}

impl std::ops::Add<&KiidPath> for KiidPath {
    type Output = KiidPath;

    fn add(mut self, rhs: &KiidPath) -> KiidPath {
        self += rhs;
        self
    }
}

/// RAII port of `KIID_NIL_SET_RESET`: enables nil-uuid generation for the
/// guard's lifetime (used while loading footprints/symbols).
pub struct KiidNilSetReset {
    _private: (),
}

impl KiidNilSetReset {
    #[allow(clippy::new_without_default)] // RAII guard; a Default impl would hide the side effect
    pub fn new() -> Self {
        Kiid::create_nil_uuids(true);
        KiidNilSetReset { _private: () }
    }
}

impl Drop for KiidNilSetReset {
    fn drop(&mut self) {
        Kiid::create_nil_uuids(false);
    }
}

#[cfg(test)]
mod tests {
    //! Ported from `qa/tests/common/test_kiid.cpp` (suite `Kiid`).

    use super::*;
    use std::collections::HashSet;

    // BOOST_AUTO_TEST_CASE( Seeding )
    #[test]
    fn seeding() {
        Kiid::seed_generator(0);

        let a0 = Kiid::new();
        let b0 = Kiid::new();
        let c0 = Kiid::new();
        let d0 = Kiid::new();

        // Make sure the hashes (here: the ids themselves) are unique
        let set: HashSet<Kiid> = [a0, b0, c0, d0].into_iter().collect();
        assert_eq!(set.len(), 4);

        Kiid::seed_generator(0);

        assert_eq!(Kiid::new(), a0);
        assert_eq!(Kiid::new(), b0);
        assert_eq!(Kiid::new(), c0);
        assert_eq!(Kiid::new(), d0);

        // Restore unseeded behavior for the other tests on this thread.
        SEEDED_STATE.with(|s| s.set(None));
    }

    // BOOST_AUTO_TEST_CASE( KiidPathTest )
    #[test]
    fn kiid_path_test() {
        let (a, b, c, d) = (Kiid::new(), Kiid::new(), Kiid::new(), Kiid::new());

        let path1 = KiidPath(vec![a, b, c, d]);
        let path2 = KiidPath(vec![b, c, d]);

        assert!(path1.ends_with(&path2));
        assert!(!path2.ends_with(&path1));
    }

    // BOOST_AUTO_TEST_CASE( LegacyTimestamp )
    #[test]
    fn legacy_timestamp() {
        let ts_a: Timestamp = 0xAABBCCDD;
        let ts_b: Timestamp = 0x00000012;

        let str_a = "AABBCCDD";
        let str_b = "00000012";

        let a = Kiid::from_timestamp(ts_a);
        let b = Kiid::from_timestamp(ts_b);

        assert_eq!(a.as_legacy_timestamp(), ts_a);
        assert_eq!(a.as_legacy_timestamp_string(), str_a);

        assert_eq!(b.as_legacy_timestamp(), ts_b);
        assert_eq!(b.as_legacy_timestamp_string(), str_b);

        assert_eq!(Kiid::from_string(str_a).as_legacy_timestamp(), ts_a);
        assert_eq!(Kiid::from_string(str_b).as_legacy_timestamp(), ts_b);

        assert_eq!(Kiid::from_string(str_a).as_legacy_timestamp_string(), str_a);
        assert_eq!(Kiid::from_string(str_b).as_legacy_timestamp_string(), str_b);
    }

    // BOOST_AUTO_TEST_CASE( CombineDeterministic )
    #[test]
    fn combine_deterministic() {
        let a = Kiid::new();
        let b = Kiid::new();
        let c = Kiid::new();

        // Combining the same two KIIDs should always produce the same result
        let combined1 = Kiid::combine(&a, &b);
        let combined2 = Kiid::combine(&a, &b);
        assert_eq!(combined1.as_string(), combined2.as_string());

        // Combined result should be different from inputs
        assert_ne!(combined1, a);
        assert_ne!(combined1, b);

        // Different inputs should produce different outputs
        let combined3 = Kiid::combine(&a, &c);
        assert_ne!(combined1, combined3);

        // XOR is commutative
        let combined4 = Kiid::combine(&b, &a);
        assert_eq!(combined1.as_string(), combined4.as_string());
    }

    // BOOST_AUTO_TEST_CASE( CombineWithKnownValues )
    #[test]
    fn combine_with_known_values() {
        let a = Kiid::from_string("00000000-0000-0000-0000-000000000001");
        let b = Kiid::from_string("00000000-0000-0000-0000-000000000002");

        let combined = Kiid::combine(&a, &b);

        // XOR of 0x01 and 0x02 = 0x03
        assert_eq!(combined.as_string(), "00000000-0000-0000-0000-000000000003");

        // Combining with self should give all zeros
        let self_combined = Kiid::combine(&a, &a);
        assert_eq!(
            self_combined.as_string(),
            "00000000-0000-0000-0000-000000000000"
        );
    }

    // BOOST_AUTO_TEST_CASE( CombineUniqueness )
    #[test]
    fn combine_uniqueness() {
        let ids: Vec<Kiid> = (0..10).map(|_| Kiid::new()).collect();

        let mut combinations: HashSet<String> = HashSet::new();

        for i in 0..ids.len() {
            for j in (i + 1)..ids.len() {
                combinations.insert(Kiid::combine(&ids[i], &ids[j]).as_string());
            }
        }

        // All 45 unique unordered pairs (10*9/2) should produce unique results
        assert_eq!(combinations.len(), 45);
    }

    // --- Additional tests covering kiid.cpp semantics not in the C++ suite ---

    #[test]
    fn nil_and_default() {
        assert_eq!(NIL_UUID.as_string(), "00000000-0000-0000-0000-000000000000");
        assert!(NIL_UUID.is_legacy_timestamp());
        assert_eq!(NIL_UUID.as_legacy_timestamp(), 0);
    }

    #[test]
    fn sniff_test() {
        assert!(Kiid::sniff_test("00000000-0000-0000-0000-000000000000"));
        assert!(Kiid::sniff_test("aA000000-0000-0000-0000-00000000000f"));
        assert!(!Kiid::sniff_test("00000000-0000-0000-0000-00000000000")); // too short
        assert!(!Kiid::sniff_test("g0000000-0000-0000-0000-000000000000")); // non-hex
        assert!(!Kiid::sniff_test(""));
    }

    #[test]
    fn short_legacy_timestamp_strings() {
        // C++ substr clamping: "ABCD" fills only the last two octets.
        assert_eq!(Kiid::from_string("ABCD").as_legacy_timestamp(), 0xABCD);
        assert_eq!(Kiid::from_string("1").as_legacy_timestamp(), 0x1);
        assert_eq!(Kiid::from_string("ABC").as_legacy_timestamp(), 0xABC);
    }

    #[test]
    fn unparsable_string_yields_random() {
        let a = Kiid::from_string("not-a-uuid-at-all-no-sir");
        let b = Kiid::from_string("not-a-uuid-at-all-no-sir");
        // Fallback is a fresh random uuid each time.
        assert_ne!(a, b);
    }

    #[test]
    fn create_nil_uuids_guard() {
        {
            let _guard = KiidNilSetReset::new();
            assert_eq!(Kiid::new(), NIL_UUID);
            assert_eq!(Kiid::default(), NIL_UUID);
        }
        assert_ne!(Kiid::new(), NIL_UUID);
    }

    #[test]
    fn increment_carries() {
        let mut k = Kiid::from_string("00000000-0000-0000-0000-0000000000ff");
        k.increment();
        assert_eq!(k.as_string(), "00000000-0000-0000-0000-000000000100");

        let mut max = Kiid::from_string("ffffffff-ffff-ffff-ffff-ffffffffffff");
        max.increment();
        assert_eq!(max, NIL_UUID);
    }

    #[test]
    fn convert_timestamp_to_uuid() {
        let mut k = Kiid::from_timestamp(0x1234);
        assert!(k.is_legacy_timestamp());
        k.convert_timestamp_to_uuid();
        assert!(!k.is_legacy_timestamp());

        let mut real = Kiid::from_string("12345678-9abc-def0-1234-56789abcdef0");
        let before = real;
        real.convert_timestamp_to_uuid();
        assert_eq!(real, before); // no change for non-timestamps
    }

    #[test]
    fn path_make_relative_to() {
        let (a, b, c, d) = (Kiid::new(), Kiid::new(), Kiid::new(), Kiid::new());

        let mut full = KiidPath(vec![a, b, c, d]);
        let prefix = KiidPath(vec![a, b]);
        assert!(full.make_relative_to(&prefix));
        assert_eq!(full, KiidPath(vec![c, d]));

        let mut other = KiidPath(vec![a, b]);
        let not_prefix = KiidPath(vec![b, a]);
        assert!(!other.make_relative_to(&not_prefix));
        assert_eq!(other, KiidPath(vec![a, b])); // unchanged on failure
    }

    #[test]
    fn path_string_round_trip() {
        let path = KiidPath(vec![Kiid::new(), Kiid::new()]);
        let s = path.as_string();
        assert!(s.starts_with('/'));
        assert_eq!(KiidPath::from_string(&s), path);
        assert_eq!(KiidPath::from_string(""), KiidPath::new());
    }

    #[test]
    fn path_ordering_size_first() {
        let a = Kiid::from_string("00000000-0000-0000-0000-000000000001");
        let b = Kiid::from_string("00000000-0000-0000-0000-000000000002");

        // Shorter path sorts first regardless of contents (C++ operator<).
        assert!(KiidPath(vec![b]) < KiidPath(vec![a, a]));
        assert!(KiidPath(vec![a, a]) < KiidPath(vec![a, b]));
    }

    #[test]
    fn path_concat() {
        let a = Kiid::new();
        let b = Kiid::new();
        let joined = KiidPath(vec![a]) + &KiidPath(vec![b]);
        assert_eq!(joined, KiidPath(vec![a, b]));
    }

    #[test]
    fn serde_round_trip() {
        let k = Kiid::from_string("12345678-9abc-def0-1234-56789abcdef0");
        let json = serde_json::to_string(&k).unwrap();
        assert_eq!(json, "\"12345678-9abc-def0-1234-56789abcdef0\"");
        let back: Kiid = serde_json::from_str(&json).unwrap();
        assert_eq!(back, k);
    }
}
