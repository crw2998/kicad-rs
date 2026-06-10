//! `PAGE_INFO` minimal port (`include/page_info.h`, `common/page_info.cpp`).
//!
//! Paper sizes are stored in mils (1/1000 inch), like the C++.

use kicad_math::Vector2D;

/// `PAGE_SIZE_TYPE` (`page_info.h:49`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::upper_case_acronyms)]
pub enum PageSizeType {
    A5,
    A4,
    A3,
    A2,
    A1,
    A0,
    A,
    B,
    C,
    D,
    E,
    GERBER,
    USLetter,
    USLegal,
    USLedger,
    User,
}

impl PageSizeType {
    /// `magic_enum::enum_name` equivalent (used by `GetTypeAsString`).
    pub fn name(self) -> &'static str {
        match self {
            PageSizeType::A5 => "A5",
            PageSizeType::A4 => "A4",
            PageSizeType::A3 => "A3",
            PageSizeType::A2 => "A2",
            PageSizeType::A1 => "A1",
            PageSizeType::A0 => "A0",
            PageSizeType::A => "A",
            PageSizeType::B => "B",
            PageSizeType::C => "C",
            PageSizeType::D => "D",
            PageSizeType::E => "E",
            PageSizeType::GERBER => "GERBER",
            PageSizeType::USLetter => "USLetter",
            PageSizeType::USLegal => "USLegal",
            PageSizeType::USLedger => "USLedger",
            PageSizeType::User => "User",
        }
    }

    /// `magic_enum::enum_cast` with `case_insensitive` (used by
    /// `PAGE_INFO::SetType(wxString)`).
    pub fn from_name(name: &str) -> Option<PageSizeType> {
        const ALL: [PageSizeType; 16] = [
            PageSizeType::A5,
            PageSizeType::A4,
            PageSizeType::A3,
            PageSizeType::A2,
            PageSizeType::A1,
            PageSizeType::A0,
            PageSizeType::A,
            PageSizeType::B,
            PageSizeType::C,
            PageSizeType::D,
            PageSizeType::E,
            PageSizeType::GERBER,
            PageSizeType::USLetter,
            PageSizeType::USLegal,
            PageSizeType::USLedger,
            PageSizeType::User,
        ];

        ALL.iter().copied().find(|t| t.name().eq_ignore_ascii_case(name))
    }
}

/// `EDA_UNIT_UTILS::Mm2mils` (`common/eda_units.cpp:76`).
fn mm2mils(v: f64) -> f64 {
    kicad_core::kiround(v * 1000.0 / 25.4) as f64
}

/// `PAGE_INFO` — page size in mils plus portrait flag.
#[derive(Debug, Clone, PartialEq)]
pub struct PageInfo {
    page_type: PageSizeType,
    /// Size in mils (`m_size`).
    size: Vector2D,
    portrait: bool,
}

/// `PAGE_INFO::s_user_width` / `s_user_height` defaults.
const USER_WIDTH_MILS: f64 = 17000.0;
const USER_HEIGHT_MILS: f64 = 11000.0;

/// `PAGE_INFO::standardPageSizes` (`common/page_info.cpp:46`).
/// All defined as landscape.
fn standard_size_mils(t: PageSizeType) -> Vector2D {
    match t {
        PageSizeType::A5 => Vector2D::new(mm2mils(210.0), mm2mils(148.0)),
        PageSizeType::A4 => Vector2D::new(mm2mils(297.0), mm2mils(210.0)),
        PageSizeType::A3 => Vector2D::new(mm2mils(420.0), mm2mils(297.0)),
        PageSizeType::A2 => Vector2D::new(mm2mils(594.0), mm2mils(420.0)),
        PageSizeType::A1 => Vector2D::new(mm2mils(841.0), mm2mils(594.0)),
        PageSizeType::A0 => Vector2D::new(mm2mils(1189.0), mm2mils(841.0)),
        PageSizeType::A => Vector2D::new(11000.0, 8500.0),
        PageSizeType::B => Vector2D::new(17000.0, 11000.0),
        PageSizeType::C => Vector2D::new(22000.0, 17000.0),
        PageSizeType::D => Vector2D::new(34000.0, 22000.0),
        PageSizeType::E => Vector2D::new(44000.0, 34000.0),
        PageSizeType::GERBER => Vector2D::new(32000.0, 32000.0),
        PageSizeType::User => Vector2D::new(USER_WIDTH_MILS, USER_HEIGHT_MILS),
        PageSizeType::USLetter => Vector2D::new(11000.0, 8500.0),
        PageSizeType::USLegal => Vector2D::new(14000.0, 8500.0),
        PageSizeType::USLedger => Vector2D::new(17000.0, 11000.0),
    }
}

impl Default for PageInfo {
    /// `PAGE_INFO( PAGE_SIZE_TYPE aType = PAGE_SIZE_TYPE::A3, ... )`.
    fn default() -> Self {
        PageInfo::new(PageSizeType::A3, false)
    }
}

impl PageInfo {
    /// `PAGE_INFO::PAGE_INFO( PAGE_SIZE_TYPE, bool )`.
    pub fn new(page_type: PageSizeType, is_portrait: bool) -> Self {
        let mut info = PageInfo {
            page_type: PageSizeType::A4,
            size: Vector2D::new(USER_WIDTH_MILS, USER_HEIGHT_MILS),
            portrait: false,
        };
        info.set_type(page_type, is_portrait);
        info
    }

    /// `PAGE_INFO::SetType( PAGE_SIZE_TYPE, bool )` (`page_info.cpp:117`).
    pub fn set_type(&mut self, page_type: PageSizeType, is_portrait: bool) -> bool {
        self.page_type = page_type;
        self.size = standard_size_mils(page_type);
        self.update_portrait();

        if is_portrait {
            // all standard sizes are landscape, swap x and y
            std::mem::swap(&mut self.size.x, &mut self.size.y);
            self.update_portrait();
        }

        true
    }

    /// `PAGE_INFO::SetType( const wxString&, bool )`.
    pub fn set_type_by_name(&mut self, name: &str, is_portrait: bool) -> bool {
        match PageSizeType::from_name(name) {
            Some(t) => self.set_type(t, is_portrait),
            None => false,
        }
    }

    fn update_portrait(&mut self) {
        self.portrait = self.size.y > self.size.x;
    }

    /// `GetType`.
    pub fn get_type(&self) -> PageSizeType {
        self.page_type
    }

    /// `GetTypeAsString`.
    pub fn get_type_as_string(&self) -> &'static str {
        self.page_type.name()
    }

    /// `IsCustom`.
    pub fn is_custom(&self) -> bool {
        self.page_type == PageSizeType::User
    }

    /// `IsPortrait`.
    pub fn is_portrait(&self) -> bool {
        self.portrait
    }

    /// `SetPortrait` (`page_info.cpp:166`).
    pub fn set_portrait(&mut self, is_portrait: bool) {
        if self.portrait != is_portrait {
            std::mem::swap(&mut self.size.x, &mut self.size.y);
            self.portrait = is_portrait;
        }
    }

    /// `GetSizeMils`.
    pub fn get_size_mils(&self) -> Vector2D {
        self.size
    }

    /// `GetWidthMils`.
    pub fn get_width_mils(&self) -> f64 {
        self.size.x
    }

    /// `GetHeightMils`.
    pub fn get_height_mils(&self) -> f64 {
        self.size.y
    }

    /// `SetWidthMils` (`page_info.cpp:210`).
    pub fn set_width_mils(&mut self, width_mils: f64) {
        if self.size.x != width_mils {
            self.size.x = width_mils.max(10.0);
            self.page_type = PageSizeType::User;
            self.update_portrait();
        }
    }

    /// `SetHeightMils` (`page_info.cpp:224`).
    pub fn set_height_mils(&mut self, height_mils: f64) {
        if self.size.y != height_mils {
            self.size.y = height_mils.max(10.0);
            self.page_type = PageSizeType::User;
            self.update_portrait();
        }
    }

    /// `GetWidthIU`.
    pub fn get_width_iu(&self, iu_scale: f64) -> i32 {
        (iu_scale * self.get_width_mils()) as i32
    }

    /// `GetHeightIU`.
    pub fn get_height_iu(&self, iu_scale: f64) -> i32 {
        (iu_scale * self.get_height_mils()) as i32
    }

    /// `PAGE_INFO::Format( OUTPUTFORMATTER* )` (`common/page_info.cpp:238`).
    pub fn format(&self, f: &mut dyn kicad_sexpr::richio::OutputFormatter) {
        let type_str = self.get_type_as_string();
        f.write_str(&format!("(paper {}", f.quotes(type_str)));

        // The page dimensions are only required for user defined page sizes.
        // Internally, the page size is in mils.
        if self.get_type() == PageSizeType::User {
            f.write_str(&format!(
                " {} {}",
                kicad_sexpr::format_double_2_str(self.get_width_mils() * 25.4 / 1000.0),
                kicad_sexpr::format_double_2_str(self.get_height_mils() * 25.4 / 1000.0)
            ));
        }

        if !self.is_custom() && self.is_portrait() {
            f.write_str(" portrait");
        }

        f.write_str(")");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_paper() {
        use kicad_sexpr::StringFormatter;

        let mut f = StringFormatter::new();
        PageInfo::new(PageSizeType::A4, false).format(&mut f);
        assert_eq!(f.get_string(), "(paper \"A4\")");

        let mut f = StringFormatter::new();
        PageInfo::new(PageSizeType::A3, true).format(&mut f);
        assert_eq!(f.get_string(), "(paper \"A3\" portrait)");

        let mut f = StringFormatter::new();
        let mut user = PageInfo::new(PageSizeType::User, false);
        user.set_width_mils(mm2mils(200.0) as f64);
        user.set_height_mils(mm2mils(100.0) as f64);
        user.format(&mut f);
        // 7874 mils * 25.4 / 1000 = 199.9996, 3937 mils -> 99.9998
        assert_eq!(f.get_string(), "(paper \"User\" 199.9996 99.9998)");
    }

    #[test]
    fn standard_sizes() {
        // A4 landscape: 297mm x 210mm = 11693 x 8268 mils (KiROUND)
        let a4 = PageInfo::new(PageSizeType::A4, false);
        assert_eq!(a4.get_size_mils(), Vector2D::new(11693.0, 8268.0));
        assert!(!a4.is_portrait());

        let a4p = PageInfo::new(PageSizeType::A4, true);
        assert_eq!(a4p.get_size_mils(), Vector2D::new(8268.0, 11693.0));
        assert!(a4p.is_portrait());

        let gerber = PageInfo::new(PageSizeType::GERBER, false);
        assert_eq!(gerber.get_size_mils(), Vector2D::new(32000.0, 32000.0));
    }

    #[test]
    fn type_names() {
        assert_eq!(PageSizeType::from_name("a4"), Some(PageSizeType::A4));
        assert_eq!(PageSizeType::from_name("USLetter"), Some(PageSizeType::USLetter));
        assert_eq!(PageSizeType::from_name("bogus"), None);
    }
}
