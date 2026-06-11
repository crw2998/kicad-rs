//! Port of `drc_test_provider_text_mirroring.cpp`.
//!
//! Text mirroring tests: mirrored text on a front layer
//! (`DRCE_MIRRORED_TEXT_ON_FRONT_LAYER`) and non-mirrored text on a back layer
//! (`DRCE_NONMIRRORED_TEXT_ON_BACK_LAYER`). Pure layer/mirror-flag logic.

use kicad_pcb::layer_ids::PcbLayerId;

use crate::drc_item::{DrcCode, DrcItem as DrcViolation};
use crate::test_provider::{DrcTestContext, DrcTestProvider};

/// `LSET( { F_Cu, F_SilkS, F_Mask, F_Fab } )`.
fn is_top_layer(layer: PcbLayerId) -> bool {
    matches!(
        layer,
        PcbLayerId::FCu | PcbLayerId::FSilkS | PcbLayerId::FMask | PcbLayerId::FFab
    )
}

/// `LSET( { B_Cu, B_SilkS, B_Mask, B_Fab } )`.
fn is_bottom_layer(layer: PcbLayerId) -> bool {
    matches!(
        layer,
        PcbLayerId::BCu | PcbLayerId::BSilkS | PcbLayerId::BMask | PcbLayerId::BFab
    )
}

/// Input snapshot for one text-like item.
#[derive(Debug, Clone)]
pub struct TextMirrorInput {
    pub uuid: String,
    pub layer: PcbLayerId,
    /// `EDA_TEXT::IsMirrored()`.
    pub mirrored: bool,
    /// `IsVisible()`.
    pub visible: bool,
    /// `board->IsLayerEnabled( layer )`.
    pub layer_enabled: bool,
    /// `board->IsLayerVisible( layer )`.
    pub layer_visible: bool,
}

/// `DRC_TEST_PROVIDER_TEXT_MIRRORING`.
pub struct TextMirroringProvider {
    texts: Vec<TextMirrorInput>,
}

impl TextMirroringProvider {
    pub fn new(texts: Vec<TextMirrorInput>) -> Self {
        TextMirroringProvider { texts }
    }
}

impl DrcTestProvider for TextMirroringProvider {
    fn name(&self) -> &str {
        "text_mirroring"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        for text in &self.texts {
            if !text.visible || !text.layer_enabled || !text.layer_visible {
                continue;
            }

            // checkTextMirroring(item, text, isMirrored=true, MIRRORED_ON_FRONT)
            if is_top_layer(text.layer) && text.mirrored {
                report(ctx, text, DrcCode::MirroredTextOnFrontLayer);
            }

            // checkTextMirroring(item, text, isMirrored=false, NONMIRRORED_ON_BACK)
            if is_bottom_layer(text.layer) && !text.mirrored {
                report(ctx, text, DrcCode::NonmirroredTextOnBackLayer);
            }
        }
        true
    }
}

fn report(ctx: &mut DrcTestContext, text: &TextMirrorInput, code: DrcCode) {
    let mut drc = DrcViolation::create(code);
    drc.set_items(vec![text.uuid.clone()]);
    ctx.report_violation(drc);
}
