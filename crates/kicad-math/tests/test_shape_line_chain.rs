//! Ported from `qa/tests/libs/kimath/geometry/test_shape_line_chain.cpp`.

mod geom_fixtures;

use geom_fixtures::{is_outline_valid, v};
use kicad_math::eda_angle::ANGLE_180;
use kicad_math::shape_arc::ShapeArc;
use kicad_math::shape_line_chain::{ShapeLineChain, SHAPE_IS_PT};
use kicad_math::vector2d::Vector2I;
use kicad_math::ARC_HIGH_DEF;
use kicad_math::Seg;

/// `SLC_CASES` fixture
struct SlcCases {
    circle1_arc: ShapeLineChain,
    circle2_arcs: ShapeLineChain,
    arcs_coincident: ShapeLineChain,
    arcs_coincident_closed: ShapeLineChain,
    arcs_independent: ShapeLineChain,
    duplicate_arcs: ShapeLineChain,
    arcs_and_seg_mixed: ShapeLineChain,
    arc_and_point: ShapeLineChain,
    seg_and_arc_coincident: ShapeLineChain,
    empty_chain: ShapeLineChain,
    one_point: ShapeLineChain,
    two_points: ShapeLineChain,
    three_points: ShapeLineChain,
}

impl SlcCases {
    fn new() -> Self {
        let arc_circle = ShapeArc::from_three_points(
            v(183450000, 128360000),
            v(183850000, 128360000),
            v(183450000, 128360000),
            0,
        );

        let arc0a = ShapeArc::from_three_points(
            v(183450000, 128360000),
            v(183650000, 128560000),
            v(183850000, 128360000),
            0,
        );

        let arc0b = ShapeArc::from_three_points(
            v(183850000, 128360000),
            v(183650000, 128160000),
            v(183450000, 128360000),
            0,
        );

        let arc1 = ShapeArc::from_three_points(
            v(183850000, 128360000),
            v(183638550, 128640305),
            v(183500000, 129204974),
            0,
        );

        let arc2 = ShapeArc::from_three_points(
            v(283450000, 228360000),
            v(283650000, 228560000),
            v(283850000, 228360000),
            0,
        );

        let arc3 =
            ShapeArc::from_three_points(v(0, 0), v(24142136, 10000000), v(0, 20000000), 0);

        let mut circle1_arc = ShapeLineChain::new();
        circle1_arc.append_arc_with_accuracy(&arc_circle, ARC_HIGH_DEF);
        circle1_arc.set_closed(true);

        let mut circle2_arcs = ShapeLineChain::new();
        circle2_arcs.append_arc_with_accuracy(&arc0a, ARC_HIGH_DEF);
        circle2_arcs.append_arc_with_accuracy(&arc0b, ARC_HIGH_DEF);
        circle2_arcs.set_closed(true);

        let mut arcs_coincident = ShapeLineChain::new();
        arcs_coincident.append_arc_with_accuracy(&arc0a, ARC_HIGH_DEF);
        arcs_coincident.append_arc_with_accuracy(&arc1, ARC_HIGH_DEF);

        let mut arcs_coincident_closed = arcs_coincident.clone();
        arcs_coincident_closed.set_closed(true);

        let mut arcs_independent = ShapeLineChain::new();
        arcs_independent.append_arc_with_accuracy(&arc0a, ARC_HIGH_DEF);
        arcs_independent.append_arc_with_accuracy(&arc2, ARC_HIGH_DEF);

        let mut duplicate_arcs = arcs_coincident.clone();
        duplicate_arcs.append_arc_with_accuracy(&arc1, ARC_HIGH_DEF);

        let mut arc_and_point = ShapeLineChain::new();
        arc_and_point.append_arc_with_accuracy(&arc0a, ARC_HIGH_DEF);
        arc_and_point.append(v(233450000, 228360000));

        let mut arcs_and_seg_mixed = arc_and_point.clone();
        arcs_and_seg_mixed.append_arc_with_accuracy(&arc2, ARC_HIGH_DEF);

        let mut one_point = ShapeLineChain::new();
        one_point.append(v(233450000, 228360000));

        let mut two_points = ShapeLineChain::new();
        two_points.append(v(233450000, 228360000));
        two_points.append(v(263450000, 258360000));

        let mut three_points = two_points.clone();
        three_points.append(v(263450000, 308360000));

        let mut seg_and_arc_coincident = ShapeLineChain::new();
        seg_and_arc_coincident.append(v(0, 20000000));
        seg_and_arc_coincident.append_arc_with_accuracy(&arc3, ARC_HIGH_DEF);

        SlcCases {
            circle1_arc,
            circle2_arcs,
            arcs_coincident,
            arcs_coincident_closed,
            arcs_independent,
            duplicate_arcs,
            arcs_and_seg_mixed,
            arc_and_point,
            seg_and_arc_coincident,
            empty_chain: ShapeLineChain::new(),
            one_point,
            two_points,
            three_points,
        }
    }
}

#[test]
fn clipper_constructor_case1() {
    // Case of an arc followed by a segment.  The clipper path is not in order
    // (on purpose), to simulate the typical return from clipper.
    // The z value indexes a z buffer; here we inline the pairs directly.
    let raw: &[(i32, i32, usize)] = &[
        (125663951, 120099260, 24),
        (125388111, 120170850, 25),
        (125124975, 120280270, 26),
        (124879705, 120425376, 27),
        (124657110, 120603322, 28),
        (124461556, 120810617, 29),
        (124296876, 121043198, 30),
        (124166301, 121296503, 31),
        (124072391, 121565564, 32),
        (124016988, 121845106, 33),
        (124001177, 122129646, 34),
        (124025270, 122413605, 35),
        (124088794, 122691414, 36),
        (124190502, 122957625, 37),
        (124328401, 123207018, 38),
        (124499787, 123434703, 39),
        (124598846, 123537154, 40),
        (127171000, 123786000, 4),
        (127287862, 123704439, 5),
        (127499716, 123513831, 6),
        (127682866, 123295498, 7),
        (127833720, 123053722, 8),
        (127949321, 122793242, 9),
        (128027402, 122519168, 10),
        (128066430, 122236874, 11),
        (128065642, 121951896, 12),
        (128025053, 121669823, 13),
        (127945457, 121396185, 14),
        (127828417, 121136349, 15),
        (127676227, 120895410, 16),
        (127491873, 120678094, 17),
        (127278968, 120488661, 18),
        (127041689, 120330827, 19),
        (126784688, 120207687, 20),
        (126513005, 120121655, 21),
        (126231968, 120074419, 22),
        (125947087, 120066905, 23),
    ];

    // z_values[0..4] are (-1,-1), the rest (4..41) are (0,-1)
    let z_lookup = |idx: usize| -> (i32, i32) {
        if idx < 4 {
            (SHAPE_IS_PT, SHAPE_IS_PT)
        } else {
            (0, SHAPE_IS_PT)
        }
    };

    let path: Vec<(Vector2I, (i32, i32))> = raw
        .iter()
        .map(|(x, y, z)| (v(*x, *y), z_lookup(*z)))
        .collect();

    let arcs = vec![ShapeArc::from_three_points(
        v(127171000, 123786000),
        v(126231718, 120077003),
        v(124598846, 123537154),
        0,
    )];

    let clipper2chain = ShapeLineChain::from_path_with_arcs(&path, &arcs);

    assert!(is_outline_valid(&clipper2chain));
    assert_eq!(clipper2chain.point_count(), 37);
    assert_eq!(clipper2chain.arc_count(), 1);
    assert_eq!(clipper2chain.shape_count(), 2);
    assert!(clipper2chain.is_closed());
}

#[test]
fn arc_to_polyline() {
    let mut base_chain =
        ShapeLineChain::from_points(&[v(0, 0), v(0, 1000), v(1000, 0)], false);

    let chain_insert =
        ShapeLineChain::from_points(&[v(0, 1500), v(1500, 1500), v(1500, 0)], false);

    let arc_insert1 = ShapeLineChain::from_arc(
        &ShapeArc::from_center_start_angle(v(0, -100), v(0, -200), ANGLE_180, 0),
        false,
        Some(ARC_HIGH_DEF),
    );

    let arc_insert2 = ShapeLineChain::from_arc(
        &ShapeArc::from_center_start_angle(v(0, 500), v(0, 400), ANGLE_180, 0),
        false,
        Some(ARC_HIGH_DEF),
    );

    assert_eq!(base_chain.cshapes().len(), base_chain.cpoints().len());
    assert_eq!(arc_insert1.cshapes().len(), arc_insert1.cpoints().len());
    assert_eq!(arc_insert2.cshapes().len(), arc_insert2.cpoints().len());

    assert!(is_outline_valid(&base_chain));
    assert!(is_outline_valid(&arc_insert1));
    assert!(is_outline_valid(&arc_insert2));

    base_chain.insert_arc_with_accuracy(
        0,
        &ShapeArc::from_center_start_angle(v(0, -100), v(0, -200), ANGLE_180, 0),
        ARC_HIGH_DEF,
    );
    assert!(is_outline_valid(&base_chain));
    assert_eq!(base_chain.cshapes().len(), base_chain.cpoints().len());

    base_chain.replace_chain(0, 2, &chain_insert);
    assert!(is_outline_valid(&base_chain));
    assert_eq!(base_chain.cshapes().len(), base_chain.cpoints().len());
}

#[test]
fn arc_to_polyline_large_coords() {
    let mut base_chain =
        ShapeLineChain::from_points(&[v(0, 0), v(0, 100000), v(100000, 0)], false);

    let chain_insert = ShapeLineChain::from_points(
        &[v(0, 1500000), v(1500000, 1500000), v(1500000, 0)],
        false,
    );

    base_chain.append_arc_with_accuracy(
        &ShapeArc::from_center_start_angle(v(200000, 0), v(300000, 100000), ANGLE_180, 0),
        ARC_HIGH_DEF,
    );

    assert!(is_outline_valid(&base_chain));
    assert_eq!(base_chain.point_count(), 11);

    base_chain.insert(9, v(250000, 0));
    assert!(is_outline_valid(&base_chain));
    assert_eq!(base_chain.point_count(), 12);
    assert_eq!(base_chain.arc_count(), 2); // Should have two arcs after the split

    base_chain.replace_chain(5, 6, &chain_insert);
    assert!(is_outline_valid(&base_chain));
    assert_eq!(base_chain.point_count(), 13); // Adding 3 points, removing 2
    assert_eq!(base_chain.arc_count(), 3); // Should have three arcs after the split

    base_chain.replace(4, 6, v(550000, 0));
    assert!(is_outline_valid(&base_chain));
    assert_eq!(base_chain.point_count(), 11); // Adding 1 point, removing 3
    assert_eq!(base_chain.arc_count(), 3); // Should still have three arcs

    // Test ClearArcs
    base_chain.set_closed(true);
    let area_prior_to_arc_removal = base_chain.area(true);
    base_chain.clear_arcs();

    assert!(is_outline_valid(&base_chain));
    assert_eq!(base_chain.cpoints().len(), base_chain.cshapes().len());
    assert_eq!(base_chain.point_count(), 11); // Same number of points
    assert_eq!(base_chain.arc_count(), 0); // All arcs removed
    assert_eq!(base_chain.area(true), area_prior_to_arc_removal); // Area unchanged
}

#[test]
fn set_closed_duplicate_point() {
    // Test from issue #9843
    let mut chain = ShapeLineChain::new();

    chain.append_arc_with_accuracy(
        &ShapeArc::from_three_points(
            v(-859598, 2559876),
            v(-1632771, 1022403),
            v(-3170244, 249230),
            0,
        ),
        ARC_HIGH_DEF,
    );

    chain.append_arc_with_accuracy(
        &ShapeArc::from_three_points(
            v(-3170244, -1657832),
            v(-292804, -317564),
            v(1047464, 2559876),
            0,
        ),
        ARC_HIGH_DEF,
    );

    chain.append(v(-859598, 2559876)); // add point that is equal to first arc start

    assert!(is_outline_valid(&chain));
    assert_eq!(chain.point_count(), 31);

    // CLOSED CHAIN
    chain.set_closed(true);
    assert_eq!(chain.cpoints().len(), chain.cshapes().len());
    assert_eq!(chain.point_count(), 30); // (-1) should have removed coincident points
    assert!(is_outline_valid(&chain));

    // Special case: arc wrapping around to start (e.g. circle)
    let mut circle2_arcs = SlcCases::new().circle2_arcs;
    assert!(is_outline_valid(&circle2_arcs));
    assert!(circle2_arcs.is_closed());
    assert_eq!(circle2_arcs.point_count(), 16);
    assert!(circle2_arcs.is_arc_segment(15));
    assert_eq!(circle2_arcs.shape_count(), 2);
    circle2_arcs.set_closed(false);
    assert!(is_outline_valid(&circle2_arcs));
    assert!(!circle2_arcs.is_closed());
    assert_eq!(circle2_arcs.point_count(), 17);
    assert!(circle2_arcs.is_arc_segment(15));
    assert!(!circle2_arcs.is_arc_segment(16)); // last point doesn't join up
}

#[test]
fn toggle_closed() {
    // (name, chain, closed, shape_count, point_count, expected_shape_count, expected_point_count)
    let cases = SlcCases::new();
    let toggle_cases: Vec<(&str, ShapeLineChain, bool, i32, i32, i32, i32)> = vec![
        ("Circle1Arc", cases.circle1_arc.clone(), true, 1, 15, 1, 16),
        ("Circle2Arcs", cases.circle2_arcs.clone(), true, 2, 16, 2, 17),
        ("ArcsCoincident", cases.arcs_coincident.clone(), false, 2, 14, 3, 14),
        (
            "ArcsCoincidentClosed",
            cases.arcs_coincident_closed.clone(),
            true,
            3,
            14,
            2,
            14,
        ),
        ("ArcsIndependent", cases.arcs_independent.clone(), false, 3, 18, 4, 18),
        ("DuplicateArcs", cases.duplicate_arcs.clone(), false, 4, 20, 5, 20),
        ("ArcAndPoint", cases.arc_and_point.clone(), false, 2, 10, 3, 10),
        ("ArcsAndSegMixed", cases.arcs_and_seg_mixed.clone(), false, 4, 19, 5, 19),
        ("OnePoint", cases.one_point.clone(), false, 0, 1, 0, 1),
        ("TwoPoints", cases.two_points.clone(), false, 1, 2, 2, 2),
        ("ThreePoints", cases.three_points.clone(), false, 2, 3, 3, 3),
    ];

    for (name, chain, closed, shape_count, point_count, exp_shape_count, exp_point_count) in
        toggle_cases
    {
        let mut slc_case = chain.clone();
        assert!(is_outline_valid(&slc_case), "{}", name);
        assert_eq!(slc_case.is_closed(), closed, "{}", name);
        assert_eq!(slc_case.shape_count(), shape_count, "{}", name);
        assert_eq!(slc_case.point_count(), point_count, "{}", name);
        slc_case.set_closed(!closed);
        assert!(is_outline_valid(&slc_case), "{}", name);
        assert_eq!(slc_case.is_closed(), !closed, "{}", name);
        assert_eq!(slc_case.shape_count(), exp_shape_count, "{}", name);
        assert_eq!(slc_case.point_count(), exp_point_count, "{}", name);
        slc_case.set_closed(closed); // toggle back to normal
        assert!(is_outline_valid(&slc_case), "{}", name);
        assert_eq!(slc_case.is_closed(), closed, "{}", name);
        assert_eq!(slc_case.shape_count(), shape_count, "{}", name);
        assert_eq!(slc_case.point_count(), point_count, "{}", name);
    }
}

#[test]
fn point_in_polygon() {
    let mut outline1 = ShapeLineChain::from_points(
        &[
            v(1316455, 913576),
            v(1316455, 901129),
            v(1321102, 901129),
            v(1322152, 901191),
            v(1323055, 901365),
            v(1323830, 901639),
            v(1324543, 902036),
            v(1325121, 902521),
            v(1325581, 903100),
            v(1325914, 903759),
            v(1326120, 904516),
            v(1326193, 905390),
            v(1326121, 906253),
            v(1325915, 907005),
            v(1325581, 907667),
            v(1325121, 908248),
            v(1324543, 908735),
            v(1323830, 909132),
            v(1323055, 909406),
            v(1322153, 909579),
            v(1321102, 909641),
            v(1317174, 909641),
            v(1317757, 909027),
            v(1317757, 913576),
        ],
        false,
    );
    let mut outline2 = ShapeLineChain::from_points(
        &[
            v(1297076, 916244),
            v(1284629, 916244),
            v(1284629, 911597),
            v(1284691, 910547),
            v(1284865, 909644),
            v(1285139, 908869),
            v(1285536, 908156),
            v(1286021, 907578),
            v(1286600, 907118),
            v(1287259, 906785),
            v(1288016, 906579),
            v(1288890, 906506),
            v(1289753, 906578),
            v(1290505, 906784),
            v(1291167, 907118),
            v(1291748, 907578),
            v(1292235, 908156),
            v(1292632, 908869),
            v(1292906, 909644),
            v(1293079, 910546),
            v(1293141, 911597),
            v(1293141, 915525),
            v(1292527, 914942),
            v(1297076, 914942),
        ],
        false,
    );

    // Test a point inside the polygon
    let point1 = v(1317757, 909133);
    let point2 = v(1292633, 914942);

    outline1.set_closed(true);
    outline2.set_closed(true);

    assert!(outline1.point_inside_chain(point1, 0, false));
    assert!(outline2.point_inside_chain(point2, 0, false));
}

#[test]
fn simplify_duplicate_point() {
    let mut chain = ShapeLineChain::new();

    chain.append(v(100, 100));
    chain.append_with_duplication(v(100, 100), true); // duplicate point to simplify
    chain.append(v(200, 100));

    assert!(is_outline_valid(&chain));
    assert_eq!(chain.point_count(), 3);

    chain.simplify(0);

    assert_eq!(chain.cpoints().len(), chain.cshapes().len());
    assert_eq!(chain.point_count(), 2); // (-1) should have removed coincident points
    assert!(is_outline_valid(&chain));
}

#[test]
fn simplify_keep_end_point() {
    let mut chain = ShapeLineChain::new();

    chain.append(v(114772424, 90949410));
    chain.append(v(114767360, 90947240));
    chain.append(v(114772429, 90947228));
    chain.set_closed(true);

    assert!(is_outline_valid(&chain));
    assert_eq!(chain.point_count(), 3);

    chain.simplify(0);

    assert_eq!(chain.cpoints().len(), chain.cshapes().len());
    assert_eq!(chain.point_count(), 3);
    assert!(is_outline_valid(&chain));
}

#[test]
fn simplify_pns_chain() {
    let mut chain = ShapeLineChain::new();
    chain.append(v(157527820, 223074385));
    chain.append(v(186541122, 159990156));
    chain.append(v(186528624, 159977658));
    chain.append(v(186528624, 159770550));
    chain.append(v(186528625, 159366691));
    chain.append(v(186541122, 159354195));
    chain.append(v(186541122, 155566877));
    chain.append(v(187291125, 154816872));
    chain.append(v(187291125, 147807837));
    chain.append(v(189301788, 145797175));
    chain.append(v(194451695, 145797175));
    chain.append(v(195021410, 146366890));

    assert!(is_outline_valid(&chain));
    assert_eq!(chain.point_count(), 12);

    chain.simplify(10);

    assert_eq!(chain.point_count(), 11);
}

#[test]
fn simplify_complex_chain() {
    let mut chain = ShapeLineChain::new();

    chain.append(v(130000, 147320));
    chain.append(v(125730, 147320));
    chain.append(v(125730, 150630));
    chain.append(v(128800, 153700));
    chain.append(v(150300, 153700));
    chain.append(v(151500, 152500));
    chain.append(v(151500, 148900));
    chain.append(v(149920, 147320));
    chain.append(v(140000, 147320));

    assert!(is_outline_valid(&chain));
    assert_eq!(chain.point_count(), 9);

    // The chain should be open, so the points should not be simplified between
    // the beginning and the end.
    chain.simplify(0);

    assert_eq!(chain.point_count(), 9);

    chain.set_closed(true);
    chain.simplify(0);

    assert_eq!(chain.point_count(), 8);
}

struct RemoveShapeCase {
    name: &'static str,
    chain: ShapeLineChain,
    shape_count: i32,
    arc_count: i32,
    remove_index: i32,
    expected_shape_count: i32,
    expected_arc_count: i32,
}

fn remove_shape_cases() -> Vec<RemoveShapeCase> {
    let c = || SlcCases::new();
    let mk = |name: &'static str,
              chain: ShapeLineChain,
              sc: i32,
              ac: i32,
              ri: i32,
              esc: i32,
              eac: i32| RemoveShapeCase {
        name,
        chain,
        shape_count: sc,
        arc_count: ac,
        remove_index: ri,
        expected_shape_count: esc,
        expected_arc_count: eac,
    };

    vec![
        mk("Circle1Arc - 1st arc - index on start", c().circle1_arc, 1, 1, 0, 0, 0),
        mk("Circle1Arc - 1st arc - index on mid", c().circle1_arc, 1, 1, 8, 0, 0),
        mk("Circle1Arc - 1st arc - index on end", c().circle1_arc, 1, 1, 14, 0, 0),
        mk("Circle1Arc - 1st arc - index on -1", c().circle1_arc, 1, 1, -1, 0, 0),
        mk("Circle1Arc - invalid index", c().circle1_arc, 1, 1, 15, 1, 1),
        mk("Circle2Arcs - 1st arc - index on start", c().circle2_arcs, 2, 2, 0, 2, 1),
        mk("Circle2Arcs - 1st arc - index on mid", c().circle2_arcs, 2, 2, 3, 2, 1),
        mk("Circle2Arcs - 1st arc - index on end", c().circle2_arcs, 2, 2, 7, 2, 1),
        mk("Circle2Arcs - 2nd arc - index on start", c().circle2_arcs, 2, 2, 8, 2, 1),
        mk("Circle2Arcs - 2nd arc - index on mid", c().circle2_arcs, 2, 2, 11, 2, 1),
        mk("Circle2Arcs - 2nd arc - index on end", c().circle2_arcs, 2, 2, 15, 2, 1),
        mk("Circle2Arcs - 2nd arc - index on -1", c().circle2_arcs, 2, 2, -1, 2, 1),
        mk("Circle2Arcs - invalid index", c().circle2_arcs, 2, 2, 16, 2, 2),
        mk("ArcsCoinc. - 1st arc - idx on start", c().arcs_coincident, 2, 2, 0, 1, 1),
        mk("ArcsCoinc. - 1st arc - idx on mid", c().arcs_coincident, 2, 2, 3, 1, 1),
        mk("ArcsCoinc. - 1st arc - idx on end", c().arcs_coincident, 2, 2, 7, 1, 1),
        mk("ArcsCoinc. - 2nd arc - idx on start", c().arcs_coincident, 2, 2, 8, 1, 1),
        mk("ArcsCoinc. - 2nd arc - idx on mid", c().arcs_coincident, 2, 2, 10, 1, 1),
        mk("ArcsCoinc. - 2nd arc - idx on end", c().arcs_coincident, 2, 2, 13, 1, 1),
        mk("ArcsCoinc. - 2nd arc - idx on -1", c().arcs_coincident, 2, 2, -1, 1, 1),
        mk("ArcsCoinc. - invalid idx", c().arcs_coincident, 2, 2, 14, 2, 2),
        mk("ArcsCoinc. - 1st arc - idx on start (rep)", c().arcs_coincident, 2, 2, 0, 1, 1),
        mk("A.Co.Closed - 1st arc - idx on start", c().arcs_coincident_closed, 3, 2, 1, 2, 1),
        mk("A.Co.Closed - 1st arc - idx on mid", c().arcs_coincident_closed, 3, 2, 3, 2, 1),
        mk("A.Co.Closed - 1st arc - idx on end", c().arcs_coincident_closed, 3, 2, 7, 2, 1),
        mk("A.Co.Closed - 2nd arc - idx on start", c().arcs_coincident_closed, 3, 2, 8, 2, 1),
        mk("A.Co.Closed - 2nd arc - idx on mid", c().arcs_coincident_closed, 3, 2, 10, 2, 1),
        mk("A.Co.Closed - 2nd arc - idx on end", c().arcs_coincident_closed, 3, 2, 13, 2, 1),
        mk("A.Co.Closed - 2nd arc - idx on -1", c().arcs_coincident_closed, 3, 2, -1, 2, 1),
        mk("A.Co.Closed - invalid idx", c().arcs_coincident_closed, 3, 2, 14, 3, 2),
        mk("ArcsIndep. - 1st arc - idx on start", c().arcs_independent, 3, 2, 0, 1, 1),
        mk("ArcsIndep. - 1st arc - idx on mid", c().arcs_independent, 3, 2, 3, 1, 1),
        mk("ArcsIndep. - 1st arc - idx on end", c().arcs_independent, 3, 2, 8, 1, 1),
        mk("ArcsIndep. - 2nd arc - idx on start", c().arcs_independent, 3, 2, 9, 1, 1),
        mk("ArcsIndep. - 2nd arc - idx on mid", c().arcs_independent, 3, 2, 12, 1, 1),
        mk("ArcsIndep. - 2nd arc - idx on end", c().arcs_independent, 3, 2, 17, 1, 1),
        mk("ArcsIndep. - 2nd arc - idx on -1", c().arcs_independent, 3, 2, -1, 1, 1),
        mk("ArcsIndep. - invalid idx", c().arcs_independent, 3, 2, 18, 3, 2),
        mk("Dup.Arcs - 1st arc - idx on start", c().duplicate_arcs, 4, 3, 0, 3, 2),
        mk("Dup.Arcs - 1st arc - idx on mid", c().duplicate_arcs, 4, 3, 3, 3, 2),
        mk("Dup.Arcs - 1st arc - idx on end", c().duplicate_arcs, 4, 3, 7, 3, 2),
        mk("Dup.Arcs - 2nd arc - idx on start", c().duplicate_arcs, 4, 3, 8, 3, 2),
        mk("Dup.Arcs - 2nd arc - idx on mid", c().duplicate_arcs, 4, 3, 10, 3, 2),
        mk("Dup.Arcs - 2nd arc - idx on end", c().duplicate_arcs, 4, 3, 13, 3, 2),
        mk("Dup.Arcs - 3rd arc - idx on start", c().duplicate_arcs, 4, 3, 14, 2, 2),
        mk("Dup.Arcs - 3rd arc - idx on mid", c().duplicate_arcs, 4, 3, 17, 2, 2),
        mk("Dup.Arcs - 3rd arc - idx on end", c().duplicate_arcs, 4, 3, 19, 2, 2),
        mk("Dup.Arcs - 3rd arc - idx on -1", c().duplicate_arcs, 4, 3, -1, 2, 2),
        mk("Dup.Arcs - invalid idx", c().duplicate_arcs, 4, 3, 20, 4, 3),
        mk("Arcs Mixed - 1st arc - idx on start", c().arcs_and_seg_mixed, 4, 2, 0, 2, 1),
        mk("Arcs Mixed - 1st arc - idx on mid", c().arcs_and_seg_mixed, 4, 2, 3, 2, 1),
        mk("Arcs Mixed - 1st arc - idx on end", c().arcs_and_seg_mixed, 4, 2, 8, 2, 1),
        mk("Arcs Mixed - Straight segment", c().arcs_and_seg_mixed, 4, 2, 9, 3, 2),
        mk("Arcs Mixed - 2nd arc - idx on start", c().arcs_and_seg_mixed, 4, 2, 10, 2, 1),
        mk("Arcs Mixed - 2nd arc - idx on mid", c().arcs_and_seg_mixed, 4, 2, 14, 2, 1),
        mk("Arcs Mixed - 2nd arc - idx on end", c().arcs_and_seg_mixed, 4, 2, 18, 2, 1),
        mk("Arcs Mixed - 2nd arc - idx on -1", c().arcs_and_seg_mixed, 4, 2, -1, 2, 1),
        mk("Arcs Mixed - invalid idx", c().arcs_and_seg_mixed, 4, 2, 19, 4, 2),
    ]
}

#[test]
fn remove_shape() {
    for c in remove_shape_cases() {
        let mut slc_case = c.chain.clone();
        assert_eq!(slc_case.shape_count(), c.shape_count, "{}", c.name);
        assert_eq!(slc_case.arc_count() as i32, c.arc_count, "{}", c.name);
        assert!(is_outline_valid(&slc_case), "{}", c.name);
        slc_case.remove_shape(c.remove_index);
        assert_eq!(slc_case.shape_count(), c.expected_shape_count, "{}", c.name);
        assert_eq!(slc_case.arc_count() as i32, c.expected_arc_count, "{}", c.name);
        assert!(is_outline_valid(&slc_case), "{}", c.name);
    }
}

#[test]
fn remove_shape_after_simplify() {
    for c in remove_shape_cases() {
        let mut slc_case = c.chain.clone();
        assert!(is_outline_valid(&slc_case), "{}", c.name);
        assert_eq!(slc_case.shape_count(), c.shape_count, "{}", c.name);
        assert_eq!(slc_case.arc_count() as i32, c.arc_count, "{}", c.name);
        slc_case.simplify(0);
        assert!(is_outline_valid(&slc_case), "{}", c.name);
        assert_eq!(slc_case.shape_count(), c.shape_count, "{}", c.name);
        assert_eq!(slc_case.arc_count() as i32, c.arc_count, "{}", c.name);
        slc_case.remove_shape(c.remove_index);
        assert!(is_outline_valid(&slc_case), "{}", c.name);
        assert_eq!(slc_case.shape_count(), c.expected_shape_count, "{}", c.name);
        assert_eq!(slc_case.arc_count() as i32, c.expected_arc_count, "{}", c.name);
    }
}

#[test]
fn shape_count() {
    let c = SlcCases::new();
    assert_eq!(c.circle1_arc.shape_count(), 1);
    assert_eq!(c.circle2_arcs.shape_count(), 2);
    assert_eq!(c.arcs_coincident.shape_count(), 2);
    assert_eq!(c.arcs_coincident_closed.shape_count(), 3);
    assert_eq!(c.duplicate_arcs.shape_count(), 4);
    assert_eq!(c.arc_and_point.shape_count(), 2);
    assert_eq!(c.arcs_and_seg_mixed.shape_count(), 4);
    assert_eq!(c.seg_and_arc_coincident.shape_count(), 2);
    assert_eq!(c.empty_chain.shape_count(), 0);
    assert_eq!(c.one_point.shape_count(), 0);
    assert_eq!(c.two_points.shape_count(), 1);
    assert_eq!(c.three_points.shape_count(), 2);
}

#[test]
fn next_shape() {
    let c = SlcCases::new();

    assert_eq!(c.circle1_arc.next_shape(0), -1); // only one arc

    assert_eq!(c.circle2_arcs.next_shape(0), 8); // next shape "Arc0b"
    assert_eq!(c.circle2_arcs.next_shape(8), -1);

    assert_eq!(c.arcs_coincident.next_shape(0), 8); // next shape "Arc1"
    assert_eq!(c.arcs_coincident.next_shape(8), -1);

    assert_eq!(c.arcs_coincident_closed.next_shape(0), 8);
    assert_eq!(c.arcs_coincident_closed.next_shape(8), 13); // hidden segment joining last/first
    assert_eq!(c.arcs_coincident_closed.next_shape(13), -1);

    assert_eq!(c.arcs_independent.next_shape(0), 8); // next shape straight seg
    assert_eq!(c.arcs_independent.next_shape(8), 9); // next shape second arc
    assert_eq!(c.arcs_independent.next_shape(9), -1);

    assert_eq!(c.duplicate_arcs.next_shape(0), 8);
    assert_eq!(c.duplicate_arcs.next_shape(8), 13);
    assert_eq!(c.duplicate_arcs.next_shape(13), 14);
    assert_eq!(c.duplicate_arcs.next_shape(14), -1);

    assert_eq!(c.arc_and_point.next_shape(0), 8);
    assert_eq!(c.arc_and_point.next_shape(8), -1);

    assert_eq!(c.arcs_and_seg_mixed.next_shape(0), 8);
    assert_eq!(c.arcs_and_seg_mixed.next_shape(8), 9);
    assert_eq!(c.arcs_and_seg_mixed.next_shape(9), 10);
    assert_eq!(c.arcs_and_seg_mixed.next_shape(10), -1);
    assert_eq!(c.arcs_and_seg_mixed.next_shape(20), -1); // invalid indices should still work
    assert_eq!(c.arcs_and_seg_mixed.next_shape(-50), -1);

    assert_eq!(c.seg_and_arc_coincident.next_shape(0), 1); // next shape Arc3
    assert_eq!(c.seg_and_arc_coincident.next_shape(1), -1);

    assert_eq!(c.empty_chain.next_shape(0), -1);
    assert_eq!(c.empty_chain.next_shape(1), -1);
    assert_eq!(c.empty_chain.next_shape(2), -1);
    assert_eq!(c.empty_chain.next_shape(-2), -1);

    assert_eq!(c.one_point.next_shape(0), -1);
    assert_eq!(c.one_point.next_shape(-1), -1);
    assert_eq!(c.one_point.next_shape(1), -1);
    assert_eq!(c.one_point.next_shape(2), -1);
    assert_eq!(c.one_point.next_shape(-2), -1);

    assert_eq!(c.two_points.next_shape(0), -1);
    assert_eq!(c.two_points.next_shape(1), -1);
    assert_eq!(c.two_points.next_shape(-1), -1);

    assert_eq!(c.three_points.next_shape(0), 1);
    assert_eq!(c.three_points.next_shape(1), -1);
    assert_eq!(c.three_points.next_shape(2), -1);
    assert_eq!(c.three_points.next_shape(-1), -1);
}

#[test]
fn append_arc() {
    // Case 1: Arc mid point nearly collinear
    {
        let arc = ShapeArc::from_three_points(v(100000, 0), v(0, 2499), v(-100000, 0), 0);
        let mut chain = ShapeLineChain::new();
        chain.append_arc_with_accuracy(&arc, ARC_HIGH_DEF);
        assert!(is_outline_valid(&chain));
        assert_eq!(chain.arc_count(), 0);
        assert_eq!(chain.point_count(), 2);
        assert_eq!(chain.cpoint(0), v(100000, 0)); // arc start
        assert_eq!(chain.cpoint(1), v(-100000, 0)); // arc end
        assert_eq!(chain.cpoint(-1), v(-100000, 0)); // arc end
    }

    // Case 2: Arc = Large Circle
    {
        let arc = ShapeArc::from_three_points(v(100000, 0), v(0, 0), v(100000, 0), 0);
        let mut chain = ShapeLineChain::new();
        chain.append_arc_with_accuracy(&arc, ARC_HIGH_DEF);
        assert!(is_outline_valid(&chain));
        assert_eq!(chain.arc_count(), 1);
        assert_eq!(chain.point_count(), 10);
        assert_eq!(chain.cpoint(0), v(100000, 0)); // arc start
        assert_eq!(chain.cpoint(9), v(100000, 0)); // arc end
        assert_eq!(chain.cpoint(-1), v(100000, 0)); // arc end
    }

    // Case 3: Arc = Small Circle (approximate to point)
    {
        let arc = ShapeArc::from_three_points(v(2499, 0), v(0, 0), v(2499, 0), 0);
        let mut chain = ShapeLineChain::new();
        chain.append_arc_with_accuracy(&arc, ARC_HIGH_DEF);
        assert!(is_outline_valid(&chain));
        assert_eq!(chain.arc_count(), 0);
        assert_eq!(chain.point_count(), 1);
        assert_eq!(chain.cpoint(0), v(2499, 0)); // arc start
    }

    // Case 3b: Small Arc (approximate to segment)
    {
        let arc = ShapeArc::from_three_points(v(1767, 0), v(2499, 2499), v(0, 1767), 0);
        let mut chain = ShapeLineChain::new();
        chain.append_arc_with_accuracy(&arc, ARC_HIGH_DEF);
        assert!(is_outline_valid(&chain));
        assert_eq!(chain.arc_count(), 0);
        assert_eq!(chain.point_count(), 2);
        assert_eq!(chain.cpoint(0), v(1767, 0)); // arc start
        assert_eq!(chain.cpoint(1), v(0, 1767)); // arc end
    }

    // Case 4: Arc = null arc (all points coincident)
    {
        let arc = ShapeArc::from_three_points(v(2499, 0), v(2499, 0), v(2499, 0), 0);
        let mut chain = ShapeLineChain::new();
        chain.append_arc_with_accuracy(&arc, ARC_HIGH_DEF);
        assert!(is_outline_valid(&chain));
        assert_eq!(chain.arc_count(), 0);
        assert_eq!(chain.point_count(), 1);
        assert_eq!(chain.cpoint(0), v(2499, 0)); // arc start
    }

    // Case 5: Arc = infinite radius (all points very close)
    {
        let arc = ShapeArc::from_three_points(v(2499, 0), v(2500, 0), v(2501, 0), 0);
        let mut chain = ShapeLineChain::new();
        chain.append_arc_with_accuracy(&arc, ARC_HIGH_DEF);
        assert!(is_outline_valid(&chain));
        assert_eq!(chain.arc_count(), 0);
        assert_eq!(chain.point_count(), 2);
        assert_eq!(chain.cpoint(0), v(2499, 0)); // arc start
        assert_eq!(chain.cpoint(1), v(2501, 0)); // arc end
    }

    // Case 6: Arc = large radius (all points very close)
    {
        let arc = ShapeArc::from_three_points(v(-100000, 0), v(0, 1), v(100000, 0), 0);
        let mut chain = ShapeLineChain::new();
        chain.append_arc_with_accuracy(&arc, ARC_HIGH_DEF);
        assert!(is_outline_valid(&chain));
        assert_eq!(chain.arc_count(), 0);
        assert_eq!(chain.point_count(), 2);
        assert_eq!(chain.cpoint(0), v(-100000, 0)); // arc start
        assert_eq!(chain.cpoint(1), v(100000, 0)); // arc end
    }
}

#[test]
fn arc_wrapping_to_start_shared_points() {
    // represent a circle with two semicircular arcs
    let arc1 = ShapeArc::from_three_points(v(100000, 0), v(0, 100000), v(-100000, 0), 0);
    let arc2 = ShapeArc::from_three_points(v(-100000, 0), v(0, -100000), v(100000, 0), 0);

    // Start a chain with the two arcs
    let mut chain = ShapeLineChain::new();
    chain.append_arc_with_accuracy(&arc1, ARC_HIGH_DEF);
    chain.append_arc_with_accuracy(&arc2, ARC_HIGH_DEF);
    assert_eq!(chain.point_count(), 13);

    // OPEN CHAIN
    // Start of the chain is not yet a shared point, so can't be an arc end either
    assert!(!chain.is_shared_pt(0));
    assert!(!chain.is_arc_end(0));
    assert!(chain.is_arc_start(0));

    // Index 6 is the shared point between the two arcs in the middle of the chain
    assert!(chain.is_shared_pt(6));
    assert!(chain.is_arc_end(6));
    assert!(chain.is_arc_start(6));

    // End index is not yet a shared point
    let end_index = chain.point_count() - 1;
    assert!(!chain.is_shared_pt(end_index));
    assert!(chain.is_arc_end(end_index));
    assert!(!chain.is_arc_start(end_index));

    for i in 0..chain.point_count() {
        assert!(chain.is_pt_on_arc(i), "i={}", i); // all points in the chain are arcs
    }

    // CLOSED CHAIN
    chain.set_closed(true);
    assert_eq!(chain.point_count(), 12); // (-1) should have removed coincident points

    // Start of the chain should be a shared point now, so can't be an arc end either
    assert!(chain.is_shared_pt(0));
    assert!(chain.is_arc_end(0));
    assert!(chain.is_arc_start(0));

    // Index 6 is the shared point between the two arcs in the middle of the chain
    assert!(chain.is_shared_pt(6));
    assert!(chain.is_arc_end(6));
    assert!(chain.is_arc_start(6));

    // End index is in the middle of an arc, so not an end point or shared point
    let end_index = chain.point_count() - 1;
    assert!(!chain.is_shared_pt(end_index));
    assert!(!chain.is_arc_end(end_index));
    assert!(!chain.is_arc_start(end_index));
}

fn build_split_test_chain() -> (Seg, Seg, ShapeArc, ShapeLineChain) {
    let seg1 = Seg::new(v(0, 100000), v(50000, 0));
    let seg2 = Seg::new(v(200000, 0), v(300000, 0));
    let arc = ShapeArc::from_center_start_angle(v(200000, 0), v(300000, 0), ANGLE_180, 0);

    // Start a chain with 2 points (seg1)
    let mut chain = ShapeLineChain::from_points(&[seg1.a, seg1.b], false);
    assert_eq!(chain.point_count(), 2);
    // Add first arc
    chain.append_arc_with_accuracy(&arc, ARC_HIGH_DEF);
    assert_eq!(chain.point_count(), 9);
    // Add two points (seg2)
    chain.append(seg2.a);
    chain.append(seg2.b);
    assert_eq!(chain.point_count(), 11);
    assert!(is_outline_valid(&chain));

    (seg1, seg2, arc, chain)
}

#[test]
fn split() {
    let (seg1, _seg2, arc, chain) = build_split_test_chain();

    // Case 1: Point not in the chain
    {
        let mut chain_copy = chain.clone();
        assert_eq!(chain_copy.split_at(v(400000, 0), false), -1);
        assert_eq!(chain_copy.point_count(), chain.point_count());
        assert_eq!(chain_copy.arc_count(), chain.arc_count());
    }

    // Case 2: Point close to start of a segment
    {
        let mut chain_copy = chain.clone();
        let split_point = seg1.a + v(5, -10);
        assert_eq!(chain_copy.split_at(split_point, false), 1);
        assert!(is_outline_valid(&chain_copy));
        assert_eq!(chain_copy.cpoint(1), split_point);
        assert_eq!(chain_copy.point_count(), chain.point_count() + 1); // new point added
        assert_eq!(chain_copy.arc_count(), chain.arc_count());
    }

    // Case 3: Point exactly on the segment
    {
        let mut chain_copy = chain.clone();
        let split_point = seg1.b;
        assert_eq!(chain_copy.split_at(split_point, false), 1);
        assert!(is_outline_valid(&chain_copy));
        assert_eq!(chain_copy.cpoint(1), split_point);
        assert_eq!(chain_copy.point_count(), chain.point_count());
        assert_eq!(chain_copy.arc_count(), chain.arc_count());
    }

    // Case 4: Point at start of arc
    {
        let mut chain_copy = chain.clone();
        let split_point = arc.get_p0();
        assert_eq!(chain_copy.split_at(split_point, false), 2);
        assert!(is_outline_valid(&chain_copy));
        assert_eq!(chain_copy.cpoint(2), split_point);
        assert_eq!(chain_copy.point_count(), chain.point_count());
        assert_eq!(chain_copy.arc_count(), chain.arc_count());
    }

    // Case 5: Point close to start of arc
    {
        let mut chain_copy = chain.clone();
        let split_point = arc.get_p0() + v(-10, 130);
        assert_eq!(chain_copy.split_at(split_point, false), 3);
        assert!(is_outline_valid(&chain_copy));
        assert_eq!(chain_copy.cpoint(3), split_point);
        assert!(chain_copy.is_shared_pt(3)); // must be a shared point
        assert_eq!(chain_copy.point_count(), chain.point_count() + 1); // new point added
        assert_eq!(chain_copy.arc_count(), chain.arc_count() + 1); // new arc created
    }
}

#[test]
fn slice() {
    let target_segment = Seg::new(v(200000, 0), v(300000, 0));
    let first_arc = ShapeArc::from_center_start_angle(v(200000, 0), v(300000, 0), ANGLE_180, 0);
    let second_arc =
        ShapeArc::from_center_start_angle(v(-200000, -200000), v(-300000, -100000), -ANGLE_180, 0);
    let tol = ShapeArc::default_accuracy_for_pcb(); // Tolerance for arc collisions

    // Start a chain with 3 points
    let mut chain = ShapeLineChain::from_points(&[v(0, 0), v(0, 100000), v(100000, 0)], false);
    assert_eq!(chain.point_count(), 3);
    // Add first arc
    chain.append_arc_with_accuracy(&first_arc, ARC_HIGH_DEF);
    assert_eq!(chain.point_count(), 10);
    // Add two points (target segment)
    chain.append(target_segment.a);
    chain.append(target_segment.b);
    assert_eq!(chain.point_count(), 12);
    // Add a second arc
    chain.append_arc_with_accuracy(&second_arc, ARC_HIGH_DEF);
    assert_eq!(chain.point_count(), 20);
    assert!(is_outline_valid(&chain));

    // Case 1: Start at arc endpoint, finish middle of arc
    {
        let slice_result = chain.slice_with_accuracy(9, 18, ARC_HIGH_DEF);
        assert!(is_outline_valid(&slice_result));

        assert_eq!(slice_result.arc_count(), 1);
        let mut expected_slice_arc0 = ShapeArc::default();
        expected_slice_arc0.construct_from_start_end_center(
            second_arc.get_p0(),
            chain.cpoint(18),
            second_arc.get_center(),
            second_arc.is_clockwise(),
            0.0,
        );

        assert_eq!(slice_result.arc(0).get_p0(), expected_slice_arc0.get_p0());
        assert!(slice_result
            .arc(0)
            .collide_point(expected_slice_arc0.get_arc_mid(), tol, None, None));
        assert!(slice_result
            .arc(0)
            .collide_point(expected_slice_arc0.get_p1(), tol, None, None));

        assert_eq!(slice_result.point_count(), 10);
        assert_eq!(slice_result.cpoint(0), first_arc.get_p1()); // equal to arc end
        assert_eq!(slice_result.cpoint(1), target_segment.a);
        assert_eq!(slice_result.cpoint(2), target_segment.b);
        assert_eq!(slice_result.cpoint(3), expected_slice_arc0.get_p0()); // equal to arc start
        assert!(slice_result.is_arc_start(3));

        for i in 4..=8 {
            assert!(!slice_result.is_arc_start(i), "i={}", i);
        }

        for i in 3..=7 {
            assert!(!slice_result.is_arc_end(i), "i={}", i);
        }

        assert!(slice_result.is_arc_end(9));
        assert_eq!(slice_result.cpoint(9), expected_slice_arc0.get_p1()); // equal to arc end
    }

    // Case 2: Start at middle of an arc, finish at arc startpoint
    {
        let slice_result = chain.slice_with_accuracy(5, 12, ARC_HIGH_DEF);
        assert!(is_outline_valid(&slice_result));

        assert_eq!(slice_result.arc_count(), 1);
        let mut expected_slice_arc0 = ShapeArc::default();
        expected_slice_arc0.construct_from_start_end_center(
            chain.cpoint(5),
            first_arc.get_p1(),
            first_arc.get_center(),
            first_arc.is_clockwise(),
            0.0,
        );

        assert_eq!(slice_result.arc(0).get_p1(), expected_slice_arc0.get_p1());
        assert!(slice_result
            .arc(0)
            .collide_point(expected_slice_arc0.get_arc_mid(), tol, None, None));
        assert!(slice_result
            .arc(0)
            .collide_point(expected_slice_arc0.get_p0(), tol, None, None));

        assert_eq!(slice_result.point_count(), 8);
        assert_eq!(slice_result.cpoint(0), expected_slice_arc0.get_p0());
        assert!(slice_result.is_arc_start(0));

        for i in 1..=4 {
            assert!(!slice_result.is_arc_start(i), "i={}", i);
        }

        for i in 0..=3 {
            assert!(!slice_result.is_arc_end(i), "i={}", i);
        }

        assert!(slice_result.is_arc_end(4));
        assert_eq!(slice_result.cpoint(4), expected_slice_arc0.get_p1());

        assert_eq!(slice_result.cpoint(5), target_segment.a);
        assert_eq!(slice_result.cpoint(6), target_segment.b);
        assert_eq!(slice_result.cpoint(7), second_arc.get_p0());
    }

    // Case 3: Full arc, nothing else
    {
        let slice_result = chain.slice_with_accuracy(3, 9, ARC_HIGH_DEF);
        assert!(is_outline_valid(&slice_result));

        assert_eq!(slice_result.arc_count(), 1);
        let slice_arc0 = slice_result.arc(0).clone();

        // Equal arc to original inserted arc
        assert_eq!(first_arc.get_p1(), slice_arc0.get_p1());
        assert_eq!(first_arc.get_arc_mid(), slice_arc0.get_arc_mid());

        assert_eq!(slice_result.point_count(), 7);
        assert_eq!(slice_result.cpoint(0), slice_arc0.get_p0());
        assert!(slice_result.is_arc_start(0));

        for i in 1..=6 {
            assert!(!slice_result.is_arc_start(i), "i={}", i);
        }

        for i in 0..=5 {
            assert!(!slice_result.is_arc_end(i), "i={}", i);
        }

        assert!(slice_result.is_arc_end(6));
        assert_eq!(slice_result.cpoint(6), slice_arc0.get_p1());
    }

    // Case 4: Full arc, and straight segments to next arc start
    {
        let slice_result = chain.slice_with_accuracy(3, 12, ARC_HIGH_DEF);
        assert!(is_outline_valid(&slice_result));

        assert_eq!(slice_result.arc_count(), 1);
        let slice_arc0 = slice_result.arc(0).clone();

        assert_eq!(first_arc.get_p1(), slice_arc0.get_p1());
        assert_eq!(first_arc.get_arc_mid(), slice_arc0.get_arc_mid());

        assert_eq!(slice_result.point_count(), 10);
        assert_eq!(slice_result.cpoint(0), slice_arc0.get_p0());
        assert!(slice_result.is_arc_start(0));

        for i in 1..=6 {
            assert!(!slice_result.is_arc_start(i), "i={}", i);
        }

        for i in 0..=5 {
            assert!(!slice_result.is_arc_end(i), "i={}", i);
        }

        assert!(slice_result.is_arc_end(6));
        assert_eq!(slice_result.cpoint(6), slice_arc0.get_p1());

        assert_eq!(slice_result.cpoint(7), target_segment.a);
        assert_eq!(slice_result.cpoint(8), target_segment.b);
        assert_eq!(slice_result.cpoint(9), second_arc.get_p0());
    }

    // Case 5: Chain ends in arc and point
    {
        let mut chain_copy = chain.clone();
        chain_copy.append(v(400000, 400000));

        let slice_result = chain_copy.slice_with_accuracy(11, -1, ARC_HIGH_DEF);
        assert!(is_outline_valid(&slice_result));
        assert_eq!(slice_result.cpoint(-1), v(400000, 400000));
    }

    // Case 6: Start to end, chain with one point
    {
        let chain_copy = SlcCases::new().one_point;

        let slice_result = chain_copy.slice_with_accuracy(0, -1, ARC_HIGH_DEF);
        assert_eq!(slice_result.point_count(), 1);
        assert_eq!(slice_result.cpoint(0), v(233450000, 228360000));
        assert_eq!(slice_result.cpoint(-1), v(233450000, 228360000));
    }

    // Case 7: Start to end, chain with two points
    {
        let chain_copy = SlcCases::new().two_points;

        let slice_result = chain_copy.slice_with_accuracy(0, -1, ARC_HIGH_DEF);
        assert_eq!(slice_result.point_count(), 2);
        assert_eq!(slice_result.cpoint(0), v(233450000, 228360000));
        assert_eq!(slice_result.cpoint(1), v(263450000, 258360000));
        assert_eq!(slice_result.cpoint(-1), v(263450000, 258360000));
    }

    // Case 8: Full 2nd arc, nothing else
    {
        let slice_result = chain.slice_with_accuracy(12, 19, ARC_HIGH_DEF);
        assert!(is_outline_valid(&slice_result));

        assert_eq!(slice_result.arc_count(), 1);
        let slice_arc0 = slice_result.arc(0).clone();

        assert_eq!(second_arc.get_p1(), slice_arc0.get_p1());
        assert_eq!(second_arc.get_arc_mid(), slice_arc0.get_arc_mid());

        assert_eq!(slice_result.point_count(), 8);
        assert_eq!(slice_result.cpoint(0), slice_arc0.get_p0());
        assert!(slice_result.is_arc_start(0));

        for i in 1..=7 {
            assert!(!slice_result.is_arc_start(i), "i={}", i);
        }

        for i in 0..=6 {
            assert!(!slice_result.is_arc_end(i), "i={}", i);
        }

        assert!(slice_result.is_arc_end(7));
        assert_eq!(slice_result.cpoint(7), slice_arc0.get_p1());
    }

    // Case 9: Start at middle of a 2nd arc, finish at end
    {
        let slice_result = chain.slice_with_accuracy(16, 19, ARC_HIGH_DEF);
        assert!(is_outline_valid(&slice_result));

        assert_eq!(slice_result.arc_count(), 1);

        let mut expected_slice_arc0 = ShapeArc::default();
        expected_slice_arc0.construct_from_start_end_center(
            chain.cpoint(16),
            second_arc.get_p1(),
            second_arc.get_center(),
            second_arc.is_clockwise(),
            0.0,
        );

        assert_eq!(slice_result.arc(0).get_p1(), expected_slice_arc0.get_p1());
        assert!(slice_result
            .arc(0)
            .collide_point(expected_slice_arc0.get_arc_mid(), tol, None, None));
        assert!(slice_result
            .arc(0)
            .collide_point(expected_slice_arc0.get_p0(), tol, None, None));

        assert_eq!(slice_result.point_count(), 4);
        assert_eq!(slice_result.cpoint(0), expected_slice_arc0.get_p0());
        assert!(slice_result.is_arc_start(0));

        for i in 1..=3 {
            assert!(!slice_result.is_arc_start(i), "i={}", i);
        }

        for i in 0..=2 {
            assert!(!slice_result.is_arc_end(i), "i={}", i);
        }

        assert!(slice_result.is_arc_end(3));
        assert_eq!(slice_result.cpoint(3), expected_slice_arc0.get_p1());
    }

    // Case 10: New chain, start at arc middle, finish at end
    {
        let mut chain10 = ShapeLineChain::new();
        chain10.append_arc_with_accuracy(&first_arc, ARC_HIGH_DEF);

        let slice_result = chain10.slice_with_accuracy(3, 6, ARC_HIGH_DEF);
        assert!(is_outline_valid(&slice_result));

        assert_eq!(slice_result.arc_count(), 1);

        let mut expected_slice_arc0 = ShapeArc::default();
        expected_slice_arc0.construct_from_start_end_center(
            chain10.cpoint(3),
            first_arc.get_p1(),
            first_arc.get_center(),
            first_arc.is_clockwise(),
            0.0,
        );

        assert_eq!(slice_result.arc(0).get_p1(), expected_slice_arc0.get_p1());
        assert!(slice_result
            .arc(0)
            .collide_point(expected_slice_arc0.get_arc_mid(), tol, None, None));
        assert!(slice_result
            .arc(0)
            .collide_point(expected_slice_arc0.get_p0(), tol, None, None));

        assert_eq!(slice_result.point_count(), 4);
        assert_eq!(slice_result.cpoint(0), expected_slice_arc0.get_p0());
        assert!(slice_result.is_arc_start(0));

        for i in 1..=3 {
            assert!(!slice_result.is_arc_start(i), "i={}", i);
        }

        for i in 0..=2 {
            assert!(!slice_result.is_arc_end(i), "i={}", i);
        }

        assert!(slice_result.is_arc_end(3));
        assert_eq!(slice_result.cpoint(3), expected_slice_arc0.get_p1());
    }
}

#[test]
fn nearest_point_pt() {
    let (_seg1, _seg2, arc, chain) = build_split_test_chain();

    let pt_on_arc_close_to_start = v(297553, 31697); // should be index 3 in chain
    let pt_on_arc_close_to_end = v(139709, 82983); // should be index 6 in chain

    assert_eq!(
        chain.nearest_point(pt_on_arc_close_to_start, true),
        pt_on_arc_close_to_start
    );
    assert_eq!(chain.nearest_point(pt_on_arc_close_to_start, false), arc.get_p0());

    assert_eq!(
        chain.nearest_point(pt_on_arc_close_to_end, true),
        pt_on_arc_close_to_end
    );
    assert_eq!(chain.nearest_point(pt_on_arc_close_to_end, false), arc.get_p1());
}

#[test]
fn replace_chain() {
    // "8949 crash"
    let line_pts = [
        v(206000000, 140110000),
        v(192325020, 140110000),
        v(192325020, 113348216),
        v(192251784, 113274980),
        v(175548216, 113274980),
        v(175474980, 113348216),
        v(175474980, 136694980),
        v(160774511, 121994511),
        v(160774511, 121693501),
        v(160086499, 121005489),
        v(159785489, 121005489),
        v(159594511, 120814511),
        v(160086499, 120814511),
        v(160774511, 120126499),
        v(160774511, 119153501),
        v(160086499, 118465489),
        v(159113501, 118465489),
        v(158425489, 119153501),
        v(158425489, 119645489),
        v(157325020, 118545020),
        v(157325020, 101925020),
        v(208674980, 101925020),
        v(208674980, 145474980),
        v(192325020, 145474980),
        v(192325020, 140110000),
    ];

    let mut base_chain = ShapeLineChain::from_points(&line_pts, false);
    base_chain.set_width(250000);
    assert_eq!(base_chain.point_count(), line_pts.len() as i32);

    let replace_chain = ShapeLineChain::from_points(&[v(192325020, 140110000)], false);
    assert_eq!(replace_chain.point_count(), 1);

    base_chain.replace_chain(1, 23, &replace_chain);

    assert_eq!(base_chain.point_count(), line_pts.len() as i32 - (23 - 1));

    // Replacing the last point in a chain is special-cased
    let last = base_chain.point_count() - 1;
    base_chain.replace(last, last, v(-1, -1));

    assert_eq!(base_chain.clast_point(), v(-1, -1));
}

#[test]
fn compare_geometry() {
    let mut chain1 = ShapeLineChain::new();
    chain1.append_xy(0, 0);
    chain1.append_xy(100, 0);
    chain1.append_xy(100, 100);
    chain1.append_xy(0, 100);
    chain1.set_closed(true);

    let mut chain2 = chain1.clone();

    // 1. Identical chains
    assert!(chain1.compare_geometry(&chain2, false, 0));

    // 2. Different chains
    chain2.set_point(2, v(101, 101));
    assert!(!chain1.compare_geometry(&chain2, false, 0));

    // 3. Epsilon tolerance
    assert!(chain1.compare_geometry(&chain2, false, 2));

    // 4. Cyclical compare (chain1 but points started at different vertex)
    let mut chain3 = ShapeLineChain::new();
    chain3.append_xy(100, 0);
    chain3.append_xy(100, 100);
    chain3.append_xy(0, 100);
    chain3.append_xy(0, 0);
    chain3.set_closed(true);

    assert!(!chain1.compare_geometry(&chain3, false, 0));
    assert!(chain1.compare_geometry(&chain3, true, 0));

    // 5. Different number of points
    chain3.append_xy(50, 50);
    assert!(!chain1.compare_geometry(&chain3, true, 0));

    // 6. Simplify check
    let mut chain4 = ShapeLineChain::new();
    chain4.append_xy(0, 0);
    chain4.append_xy(50, 0); // Collinear point
    chain4.append_xy(100, 0);
    chain4.append_xy(100, 100);
    chain4.append_xy(0, 100);
    chain4.set_closed(true);

    assert!(chain1.compare_geometry(&chain4, false, 0));
}

#[test]
fn compare_geometry_reversed() {
    // Square
    let pts_a = [v(0, 0), v(100, 0), v(100, 100), v(0, 100)];
    // Same points, same start, reversed
    let pts_b = [v(0, 0), v(0, 100), v(100, 100), v(100, 0)];

    let chain_a = ShapeLineChain::from_points(&pts_a, true);
    let chain_b = ShapeLineChain::from_points(&pts_b, true);

    assert!(!chain_a.compare_geometry(&chain_b, false, 0));
    assert!(chain_a.compare_geometry(&chain_b, true, 0));
}

#[test]
fn simplify_with_arcs() {
    let mk_arc = |s: (i32, i32), m: (i32, i32), e: (i32, i32)| {
        ShapeArc::from_three_points(v(s.0, s.1), v(m.0, m.1), v(e.0, e.1), 0)
    };

    // 1 segment, arc, 2 collinear segments
    {
        let mut original = ShapeLineChain::new();
        original.append(v(0, 0));
        original.append_arc_with_accuracy(
            &mk_arc((2000000, 0), (2500000, 500000), (3000000, 0)),
            ARC_HIGH_DEF,
        );
        original.append(v(4000000, 0));
        original.append(v(5000000, 0));

        assert!(is_outline_valid(&original));
        let before_points = original.point_count();

        let mut simplified = original.clone();
        simplified.simplify(0);

        assert_eq!(simplified.arc_count(), original.arc_count());
        assert!(simplified.point_count() < before_points);
        assert_eq!(simplified.arc(0).get_p0(), v(2000000, 0));
        assert_eq!(simplified.arc(0).get_p1(), v(3000000, 0));

        assert!(simplified.find(v(4000000, 0), 0) < 0);
        assert!(simplified.find(v(3000000, 0), 0) >= 0);
    }

    // Arc, two collinear segments
    {
        let mut original = ShapeLineChain::new();
        original.append_arc_with_accuracy(
            &mk_arc((0, 0), (1000000, 500000), (2000000, 0)),
            ARC_HIGH_DEF,
        );
        original.append(v(3000000, 0));
        original.append(v(4000000, 0));

        assert!(is_outline_valid(&original));
        let before_points = original.point_count();

        let mut simplified = original.clone();
        simplified.simplify(0);

        assert_eq!(simplified.arc_count(), 1);
        assert!(simplified.point_count() < before_points);
        assert!(is_outline_valid(&simplified));

        assert!(simplified.find(v(3000000, 0), 0) < 0);
        assert_eq!(simplified.arc(0).get_p0(), v(0, 0));
        assert_eq!(simplified.arc(0).get_p1(), v(2000000, 0));
    }

    // 2 collinear segments, arc, 2 collinear segments
    {
        let mut original = ShapeLineChain::new();
        original.append(v(0, 0));
        original.append(v(1000000, 0));
        original.append_arc_with_accuracy(
            &mk_arc((2000000, 0), (2500000, 500000), (3000000, 0)),
            ARC_HIGH_DEF,
        );
        original.append(v(4000000, 0));
        original.append(v(5000000, 0));

        assert!(is_outline_valid(&original));
        let before_points = original.point_count();
        let before_arcs = original.arc_count();

        let mut simplified = original.clone();
        simplified.simplify(0);

        assert_eq!(simplified.arc_count(), before_arcs);
        assert!(simplified.point_count() < before_points);
        assert!(is_outline_valid(&simplified));

        assert_eq!(simplified.arc(0).get_p0(), v(2000000, 0));
        assert_eq!(simplified.arc(0).get_p1(), v(3000000, 0));

        assert!(simplified.find(v(4000000, 0), 0) < 0);
        assert!(simplified.find(v(5000000, 0), 0) >= 0);
    }

    // 2 collinear segments, arc
    {
        let mut original = ShapeLineChain::new();
        original.append(v(0, 0));
        original.append(v(1000000, 0));
        original.append_arc_with_accuracy(
            &mk_arc((2000000, 0), (2500000, 500000), (3000000, 0)),
            ARC_HIGH_DEF,
        );

        assert!(is_outline_valid(&original));
        let before_points = original.point_count();

        let mut simplified = original.clone();
        simplified.simplify(0);

        assert_eq!(simplified.arc_count(), 1);
        assert!(simplified.point_count() < before_points);
        assert!(simplified.find(v(1000000, 0), 0) < 0);
        assert!(is_outline_valid(&simplified));

        assert_eq!(simplified.arc(0).get_p0(), v(2000000, 0));
        assert_eq!(simplified.arc(0).get_p1(), v(3000000, 0));
    }

    // arc at start, two collinear segments after arc
    {
        let mut original = ShapeLineChain::new();
        original.append_arc_with_accuracy(
            &mk_arc((0, 0), (1000000, 500000), (2000000, 0)),
            ARC_HIGH_DEF,
        );
        original.append(v(3000000, 0));
        original.append(v(4000000, 0));

        assert!(is_outline_valid(&original));
        let before_points = original.point_count();
        let before_arcs = original.arc_count();

        let mut simplified = original.clone();
        simplified.simplify(0);

        assert!(
            simplified.arc_count() == before_arcs || simplified.arc_count() == before_arcs - 1
        );
        assert!(simplified.point_count() < before_points);
        assert!(is_outline_valid(&simplified));
    }

    // tolerance semantics: zero vs small positive
    {
        let mut original = ShapeLineChain::new();
        original.append(v(0, 0));
        // perturb the intermediate point by 1 unit so it's not exactly collinear
        original.append(v(1000000, 1));
        original.append_arc_with_accuracy(
            &mk_arc((2000000, 0), (2500000, 500000), (3000000, 0)),
            ARC_HIGH_DEF,
        );
        original.append(v(4000000, 0));
        original.append(v(5000000, 0));

        assert!(is_outline_valid(&original));
        let before_points = original.point_count();

        let mut simplified_zero = original.clone();
        simplified_zero.simplify(0);

        // Expect a single point removal at zero tolerance
        assert_eq!(simplified_zero.point_count(), before_points - 1);

        let mut simplified_one = original.clone();
        simplified_one.simplify(1);

        // Expect one more point to be removed with tolerance 1
        assert_eq!(simplified_one.point_count(), before_points - 2);
        assert_eq!(simplified_one.arc_count(), original.arc_count());
    }

    // arc, arc (adjacent)
    {
        let mut original = ShapeLineChain::new();
        original.append_arc_with_accuracy(
            &mk_arc((0, 0), (1000000, 500000), (2000000, 0)),
            ARC_HIGH_DEF,
        );
        original.append_arc_with_accuracy(
            &mk_arc((2000000, 0), (3000000, 500000), (4000000, 0)),
            ARC_HIGH_DEF,
        );

        assert!(is_outline_valid(&original));
        let before_arcs = original.arc_count();

        let mut simplified = original.clone();
        simplified.simplify(0);

        assert_eq!(simplified.arc_count(), before_arcs);
        assert!(is_outline_valid(&simplified));

        assert_eq!(simplified.arc(0).get_p1(), simplified.arc(1).get_p0());
        assert_eq!(simplified.arc(0).get_p0(), v(0, 0));
        assert_eq!(simplified.arc(1).get_p1(), v(4000000, 0));
    }

    // segment, 2 arcs, 2 collinear segments
    {
        let mut original = ShapeLineChain::new();
        original.append(v(-1000000, 0));
        original.append_arc_with_accuracy(
            &mk_arc((0, 0), (500000, 500000), (1000000, 0)),
            ARC_HIGH_DEF,
        );
        original.append_arc_with_accuracy(
            &mk_arc((1000000, 0), (1500000, -500000), (2000000, 0)),
            ARC_HIGH_DEF,
        );
        original.append(v(3000000, 0));
        original.append(v(4000000, 0));

        assert!(is_outline_valid(&original));
        let before_points = original.point_count();
        let before_arcs = original.arc_count();

        let mut simplified = original.clone();
        simplified.simplify(0);

        assert_eq!(simplified.arc_count(), before_arcs);
        assert!(simplified.point_count() < before_points);
        assert!(is_outline_valid(&simplified));

        assert!(simplified.find(v(-1000000, 0), 0) >= 0);
        assert!(simplified.find(v(4000000, 0), 0) >= 0);
    }

    // arc, collinear point, arc
    {
        let mut original = ShapeLineChain::new();
        original.append_arc_with_accuracy(
            &mk_arc((0, 0), (1000000, 500000), (2000000, 0)),
            ARC_HIGH_DEF,
        );

        // collinear point
        original.append(v(2500000, 0));

        original.append_arc_with_accuracy(
            &mk_arc((3000000, 0), (3500000, 500000), (4000000, 0)),
            ARC_HIGH_DEF,
        );

        assert!(is_outline_valid(&original));
        let before_points = original.point_count();
        let before_arcs = original.arc_count();

        let mut simplified = original.clone();
        simplified.simplify(0);

        assert_eq!(simplified.arc_count(), before_arcs);
        assert!(simplified.point_count() < before_points);
        assert!(is_outline_valid(&simplified));

        assert_eq!(simplified.arc(0).get_p1(), v(2000000, 0));
        assert_eq!(simplified.arc(1).get_p0(), v(3000000, 0));
    }
}

#[test]
fn self_intersecting_no_intersection_open_chain() {
    let chain =
        ShapeLineChain::from_points(&[v(0, 0), v(1000, 0), v(2000, 1000), v(3000, 0)], false);

    assert!(chain.self_intersecting().is_none());
}

#[test]
fn self_intersecting_no_intersection_closed_chain() {
    let chain = ShapeLineChain::from_points(
        &[v(0, 0), v(10000, 0), v(10000, 10000), v(0, 10000)],
        true,
    );

    assert!(chain.self_intersecting().is_none());
}

#[test]
fn self_intersecting_crossing_segments() {
    // An X shape: two segments that cross
    let chain = ShapeLineChain::from_points(
        &[v(0, 0), v(10000, 10000), v(10000, 0), v(0, 10000)],
        false,
    );

    let result = chain.self_intersecting();
    let result = result.expect("expected self intersection");
    assert_eq!(result.index_our, 0);
    assert_eq!(result.index_their, 2);
}

#[test]
fn self_intersecting_closed_figure_eight() {
    // Closed bowtie: crossing at center
    let chain = ShapeLineChain::from_points(
        &[v(0, 0), v(10000, 10000), v(10000, 0), v(0, 10000)],
        true,
    );

    assert!(chain.self_intersecting().is_some());
}

#[test]
fn self_intersecting_vertex_on_segment() {
    // Third vertex lies exactly on the first segment
    let chain = ShapeLineChain::from_points(
        &[
            v(0, 0),
            v(20000, 0),
            v(20000, 10000),
            v(10000, 0),
            v(10000, -10000),
        ],
        false,
    );

    let result = chain.self_intersecting().expect("expected intersection");
    assert_eq!(result.p.x, 10000);
    assert_eq!(result.p.y, 0);
}

#[test]
fn self_intersecting_two_segments() {
    let chain = ShapeLineChain::from_points(&[v(0, 0), v(10000, 0)], false);

    assert!(chain.self_intersecting().is_none());
}

#[test]
fn self_intersecting_single_point() {
    let mut chain = ShapeLineChain::new();
    chain.append(v(0, 0));

    assert!(chain.self_intersecting().is_none());
}

#[test]
fn self_intersecting_adjacent_segments_ignored() {
    // A simple zigzag where adjacent segments share endpoints but don't self-intersect
    let chain = ShapeLineChain::from_points(
        &[
            v(0, 0),
            v(5000, 10000),
            v(10000, 0),
            v(15000, 10000),
            v(20000, 0),
        ],
        false,
    );

    assert!(chain.self_intersecting().is_none());
}

#[test]
fn self_intersecting_closed_triangle() {
    let chain = ShapeLineChain::from_points(&[v(0, 0), v(10000, 0), v(5000, 10000)], true);

    assert!(chain.self_intersecting().is_none());
}

#[test]
fn self_intersecting_closed_last_first_not_false_positive() {
    // Closed rectangle.  The last segment shares its endpoint with the first
    // segment; this must NOT be reported as a self-intersection.
    let chain = ShapeLineChain::from_points(
        &[v(0, 0), v(10000, 0), v(10000, 10000), v(0, 10000)],
        true,
    );

    assert!(chain.self_intersecting().is_none());
}

#[test]
fn self_intersecting_spatially_distant() {
    // Segments are far apart spatially, exercising the bbox rejection path
    let chain = ShapeLineChain::from_points(
        &[
            v(0, 0),
            v(1000, 0),
            v(1000, 1000000),
            v(2000, 1000000),
            v(2000, 2000000),
            v(3000, 2000000),
        ],
        false,
    );

    assert!(chain.self_intersecting().is_none());
}

#[test]
fn self_intersecting_large_non_intersecting() {
    // Build a zigzag chain with many segments that don't self-intersect
    let mut chain = ShapeLineChain::new();

    for i in 0..200 {
        chain.append(v(i * 1000, (i % 2) * 5000));
    }

    assert!(chain.self_intersecting().is_none());
}

#[test]
fn self_intersecting_large_with_crossing() {
    // Many non-intersecting segments, then one that crosses back over an earlier one
    let mut chain = ShapeLineChain::new();

    for i in 0..50 {
        chain.append(v(i * 1000, 0));
    }

    // Last segment crosses back over the first few segments
    chain.append(v(5000, 10000));
    chain.append(v(5000, -10000));

    assert!(chain.self_intersecting().is_some());
}

/// `SimplifyWithToleranceIssue22597`: a rotated rounded rectangle approximated
/// by 164 small segments must collapse substantially at 2mm tolerance.
#[test]
fn simplify_with_tolerance_issue22597() {
    let pts = [
        v(135095398, 233618441),
        v(135024554, 233546880),
        v(134887999, 233398857),
        v(134757514, 233245455),
        v(134633313, 233086923),
        v(134515595, 232923519),
        v(134404553, 232755507),
        v(134300366, 232583161),
        v(134203203, 232406759),
        v(134113222, 232226587),
        v(134030567, 232042939),
        v(133955377, 231856111),
        v(133887768, 231666408),
        v(133827854, 231474135),
        v(133775731, 231279607),
        v(133731482, 231083137),
        v(133695180, 230885045),
        v(133666884, 230685652),
        v(133646639, 230485281),
        v(133634480, 230284257),
        v(133630425, 230082907),
        v(133634480, 229881557),
        v(133646639, 229680533),
        v(133666884, 229480162),
        v(133695180, 229280769),
        v(133731482, 229082677),
        v(133775731, 228886207),
        v(133827854, 228691679),
        v(133887768, 228499406),
        v(133955377, 228309703),
        v(134030567, 228122875),
        v(134113222, 227939227),
        v(134203203, 227759055),
        v(134300366, 227582653),
        v(134404553, 227410307),
        v(134515595, 227242295),
        v(134633313, 227078891),
        v(134757514, 226920359),
        v(134887999, 226766957),
        v(135024554, 226618934),
        v(135095398, 226547373),
        v(148530427, 213112344),
        v(148601988, 213041500),
        v(148750011, 212904945),
        v(148903413, 212774460),
        v(149061945, 212650259),
        v(149225349, 212532541),
        v(149393361, 212421499),
        v(149565707, 212317312),
        v(149742109, 212220149),
        v(149922281, 212130168),
        v(150105929, 212047514),
        v(150292757, 211972323),
        v(150482460, 211904715),
        v(150674733, 211844800),
        v(150869261, 211792677),
        v(151065731, 211748428),
        v(151263823, 211712126),
        v(151463216, 211683830),
        v(151710655, 211863478),
        v(151864611, 211651426),
        v(152065961, 211647371),
        v(152267311, 211651426),
        v(152468335, 211663586),
        v(152668706, 211683830),
        v(152868099, 211712126),
        v(153066191, 211748428),
        v(153262661, 211792677),
        v(153457189, 211844800),
        v(153649462, 211904715),
        v(153839165, 211972323),
        v(154025993, 212047514),
        v(154209641, 212130168),
        v(154389813, 212220149),
        v(154566215, 212317312),
        v(154738561, 212421499),
        v(154906573, 212532541),
        v(155069977, 212650259),
        v(155228509, 212774460),
        v(155381911, 212904945),
        v(155529934, 213041500),
        v(155601495, 213112344),
        v(160551242, 218062092),
        v(160622086, 218133653),
        v(160758641, 218281676),
        v(160889126, 218435078),
        v(161013327, 218593610),
        v(161131045, 218757014),
        v(161242087, 218925026),
        v(161346274, 219097372),
        v(161443437, 219273774),
        v(161533418, 219453946),
        v(161616072, 219637594),
        v(161691263, 219824422),
        v(161758871, 220014125),
        v(161818786, 220206398),
        v(161870909, 220400926),
        v(161915158, 220597396),
        v(161951460, 220795488),
        v(161979756, 220994881),
        v(162000000, 221195252),
        v(162012160, 221396276),
        v(162016215, 221597626),
        v(162012160, 221798976),
        v(162000000, 222000000),
        v(161979756, 222200371),
        v(161951460, 222399764),
        v(161915158, 222597856),
        v(161870909, 222794326),
        v(161818786, 222988854),
        v(161758871, 223181127),
        v(161691263, 223370830),
        v(161616072, 223557658),
        v(161533418, 223741306),
        v(161443437, 223921478),
        v(161346274, 224097880),
        v(161242087, 224270226),
        v(161131045, 224438238),
        v(161013327, 224601642),
        v(160889126, 224760174),
        v(160758641, 224913576),
        v(160622086, 225061599),
        v(160551242, 225133160),
        v(147116213, 238568188),
        v(147044657, 238639037),
        v(146896633, 238775592),
        v(146743231, 238906077),
        v(146584699, 239030279),
        v(146421295, 239147996),
        v(146253283, 239259039),
        v(146080936, 239363226),
        v(145904534, 239460389),
        v(145724362, 239550371),
        v(145540714, 239633024),
        v(145353886, 239708216),
        v(145164182, 239775824),
        v(144971909, 239835739),
        v(144777380, 239887863),
        v(144580910, 239932111),
        v(144382818, 239968413),
        v(144183424, 239996709),
        v(143983053, 240016953),
        v(143782029, 240029113),
        v(143580679, 240033169),
        v(143379329, 240029113),
        v(143178305, 240016953),
        v(142977934, 239996709),
        v(142778540, 239968413),
        v(142580448, 239932111),
        v(142383978, 239887863),
        v(142189449, 239835739),
        v(141997176, 239775824),
        v(141807472, 239708216),
        v(141620644, 239633024),
        v(141436996, 239550371),
        v(141256824, 239460389),
        v(141080422, 239363226),
        v(140908075, 239259039),
        v(140740063, 239147996),
        v(140576659, 239030279),
        v(140418127, 238906077),
        v(140264725, 238775592),
        v(140116701, 238639037),
        v(140045145, 238568188),
    ];

    let mut chain = ShapeLineChain::new();
    for p in pts {
        chain.append(p);
    }

    chain.set_closed(true);

    assert!(is_outline_valid(&chain));
    let original_point_count = chain.point_count();
    assert_eq!(original_point_count, 164);

    chain.simplify(2000000);

    let simplified_count = chain.point_count();

    assert!(is_outline_valid(&chain));
    assert!(simplified_count < original_point_count);
    assert!(simplified_count <= 20, "simplified to {}", simplified_count);
}
