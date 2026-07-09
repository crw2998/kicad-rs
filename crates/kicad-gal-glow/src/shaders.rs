//! GLSL ES 3.00 (WebGL2) shader sources, translated from KiCad's GLSL 1.20
//! desktop shaders.
//!
//! Translation rules applied to every shader (documented in COVERAGE.md):
//! - `#version 120` → `#version 300 es` + `precision highp float; precision highp int;`
//! - `attribute` → `in`, `varying` → `out` (vertex) / `in` (fragment)
//! - fixed-function `gl_ModelViewProjectionMatrix` → uniform `u_mvpMatrix`
//! - `gl_Vertex` → attribute `a_position`, `gl_Color` → attribute `a_color`
//!   (carried to the fragment stage in the `v_color` varying)
//! - `gl_TexCoord[0].st` → varying `v_texCoord`; `gl_MultiTexCoord0` → `a_texcoord`
//! - `gl_FragColor` → `out vec4 fragColor`; `texture2D` → `texture`
//! - `ftransform()` → `u_mvpMatrix * a_position` (main pipeline) or `a_position`
//!   (fullscreen passes)
//!
//! The shader-mode switch semantics (`FILLED_CIRCLE=2 … HOLE_WALL=11`),
//! pixel-grid snapping (`roundr`/`roundv`), the analytic-AA distance functions,
//! and the five uniforms (`u_worldPixelSize`, `u_screenPixelSize`,
//! `u_pixelSizeMultiplier`, `u_minLinePixelWidth`, `u_antialiasingOffset`) are
//! preserved byte-for-byte in logic.

/// Vertex-attribute names (looked up via `getAttribLocation`, mirroring
/// `GPU_MANAGER::SetShader`'s `GetAttribute("a_shaderParams")`).
pub const ATTR_POSITION: &str = "a_position";
pub const ATTR_COLOR: &str = "a_color";
pub const ATTR_SHADER_PARAMS: &str = "a_shaderParams";

/// Uniform names for the main `kicad` program.
pub const U_MVP_MATRIX: &str = "u_mvpMatrix";
pub const U_WORLD_PIXEL_SIZE: &str = "u_worldPixelSize";
pub const U_SCREEN_PIXEL_SIZE: &str = "u_screenPixelSize";
pub const U_PIXEL_SIZE_MULTIPLIER: &str = "u_pixelSizeMultiplier";
pub const U_MIN_LINE_PIXEL_WIDTH: &str = "u_minLinePixelWidth";
pub const U_ANTIALIASING_OFFSET: &str = "u_antialiasingOffset";
pub const U_FONT_TEXTURE: &str = "u_fontTexture";
pub const U_FONT_TEXTURE_WIDTH: &str = "u_fontTextureWidth";

/// `FONT_TEXTURE_UNIT` — the atlas is bound to texture unit 2
/// (`opengl_gal.cpp:673`; unit 2 is reserved so SMAA can use units 0/1/3).
pub const FONT_TEXTURE_UNIT: u32 = 2;

/// The main vertex shader (`kicad_vert.glsl` → ES 3.00).
pub const KICAD_VERT: &str = r#"#version 300 es
precision highp float;
precision highp int;

const float SHADER_FILLED_CIRCLE  = 2.0;
const float SHADER_STROKED_CIRCLE = 3.0;
const float SHADER_FONT           = 4.0;
const float SHADER_LINE_A         = 5.0;
const float SHADER_LINE_B         = 6.0;
const float SHADER_LINE_C         = 7.0;
const float SHADER_LINE_D         = 8.0;
const float SHADER_LINE_E         = 9.0;
const float SHADER_LINE_F         = 10.0;
const float SHADER_HOLE_WALL      = 11.0;

const float MIN_WIDTH = 1.0;

in vec4 a_position;
in vec4 a_color;
in vec4 a_shaderParams;

uniform mat4  u_mvpMatrix;
uniform float u_worldPixelSize;
uniform vec2  u_screenPixelSize;
uniform float u_pixelSizeMultiplier;
uniform float u_minLinePixelWidth;
uniform vec2  u_antialiasingOffset;

out vec4 v_shaderParams;
out vec2 v_circleCoords;
out vec4 v_color;
out vec2 v_texCoord;

float roundr( float f, float r )
{
    return floor(f / r + 0.5) * r;
}

vec4 roundv( vec4 x, vec2 t)
{
    return vec4( roundr(x.x, t.x), roundr(x.y, t.y), x.z, x.w );
}

void computeLineCoords( bool posture, vec2 vs, vec2 vp, vec2 texcoord, vec2 dir, float lineWidth, bool endV )
{
    float lineLength = length(vs);
    vec4 screenPos = u_mvpMatrix * a_position + vec4(1, 1, 0, 0);
    float w = ((lineWidth == 0.0) ? u_worldPixelSize : lineWidth );
    float pixelWidth = roundr( w / u_worldPixelSize, 1.0 );
    float aspect = ( lineLength + w ) / w;
    vec2 s = sign( vec2( u_mvpMatrix[0][0], u_mvpMatrix[1][1] ) );

    if( pixelWidth < u_minLinePixelWidth )
        pixelWidth = u_minLinePixelWidth;

    if ( pixelWidth > 1.0 || u_pixelSizeMultiplier > 1.0 )
    {
        vec2 offsetNorm = (vs + vp) * pixelWidth / lineLength * 0.5;
        vec4 screenOffset = vec4( s.x * offsetNorm.x * u_screenPixelSize.x, s.y * offsetNorm.y * u_screenPixelSize.y, 0, 0);
        vec4 adjust = vec4(-1, -1, 0, 0);

        if( mod( pixelWidth * u_pixelSizeMultiplier, 2.0 ) > 0.9 )
        {
            adjust += vec4( u_screenPixelSize.x, u_screenPixelSize.y, 0, 0 ) * 0.5;
        }

        gl_Position = roundv(screenPos, u_screenPixelSize) + adjust + screenOffset;

        v_shaderParams[0] = SHADER_LINE_A;
    }
    else {
        vec4 pos0 = screenPos;
        pos0.xy += ( posture ? dir.xy : dir.yx ) * u_screenPixelSize / 2.0;

        if(posture)
        {
            pos0.y -= u_screenPixelSize.y * sign(vs.y) * 0.5;
        }
        else
        {
            pos0.x += u_screenPixelSize.x * sign(vs.x) * 0.5;
        }

        gl_Position = pos0 - vec4(1, 1, 0, 0);
        v_shaderParams[0] = SHADER_LINE_B;
    }

    v_shaderParams[1] = aspect;

    v_texCoord = vec2(aspect * texcoord.x, texcoord.y);
    v_color = a_color;
}


void computeCircleCoords( float mode, float vertexIndex, float radius, float lineWidth )
{
    vec4 delta;
    vec4 center = roundv( u_mvpMatrix * a_position + vec4(1, 1, 0, 0), u_screenPixelSize );
    float pixelWidth = roundr( lineWidth / u_worldPixelSize, 1.0);
    float pixelR = roundr( radius / u_worldPixelSize, 1.0);

    if( mode == SHADER_STROKED_CIRCLE)
        pixelR += pixelWidth / 2.0;

    vec4 adjust = vec4(-1, -1, 0, 0);

    if( pixelWidth < u_minLinePixelWidth )
        pixelWidth = u_minLinePixelWidth;

    if( vertexIndex == 1.0 )
    {
        v_circleCoords = vec2( -sqrt( 3.0 ), -1.0 );
        delta = vec4( -pixelR * sqrt(3.0), -pixelR, 0, 0 );
    }
    else if( vertexIndex == 2.0 )
    {
        v_circleCoords = vec2( sqrt( 3.0 ), -1.0 );
        delta = vec4( pixelR * sqrt( 3.0 ), -pixelR, 0, 0 );
    }
    else if( vertexIndex == 3.0 )
    {
        v_circleCoords = vec2( 0.0, 2.0 );
        delta = vec4( 0, 2.0 * pixelR, 0, 0 );
    }
    else if( vertexIndex == 4.0 )
    {
        v_circleCoords = vec2( -sqrt( 3.0 ), 0.0 );
        delta = vec4( 0, 0, 0, 0 );
    }
    else if( vertexIndex == 5.0 )
    {
        v_circleCoords = vec2( sqrt( 3.0 ), 0.0 );
        delta = vec4( 0, 0, 0, 0 );
    }
    else if( vertexIndex == 6.0 )
    {
        v_circleCoords = vec2( 0.0, 2.0 );
        delta = vec4( 0, 0, 0, 0 );
    }

    v_shaderParams[2] = pixelR;
    v_shaderParams[3] = pixelWidth;

    delta.x *= u_screenPixelSize.x;
    delta.y *= u_screenPixelSize.y;

    gl_Position = center + delta + adjust;
    v_color = a_color;
}

void computeHoleWallCoords( float vertexIndex, float radius, float lineWidth )
{
    vec4 delta;
    vec4 center = roundv( u_mvpMatrix * a_position + vec4(1, 1, 0, 0), u_screenPixelSize );
    float pixelWidth = roundr( lineWidth / u_worldPixelSize, 1.0 );
    if( pixelWidth < u_minLinePixelWidth )
        pixelWidth = u_minLinePixelWidth;
    float pixelR = roundr( radius / u_worldPixelSize, 1.0 ) + pixelWidth;
    vec4 adjust = vec4(-1, -1, 0, 0);

    if( vertexIndex == 1.0 )
    {
        v_circleCoords = vec2( -sqrt( 3.0 ), -1.0 );
        delta = vec4( -pixelR * sqrt(3.0), -pixelR, 0, 0 );
    }
    else if( vertexIndex == 2.0 )
    {
        v_circleCoords = vec2( sqrt( 3.0 ), -1.0 );
        delta = vec4( pixelR * sqrt( 3.0 ), -pixelR, 0, 0 );
    }
    else if( vertexIndex == 3.0 )
    {
        v_circleCoords = vec2( 0.0, 2.0 );
        delta = vec4( 0, 2.0 * pixelR, 0, 0 );
    }
    else if( vertexIndex == 4.0 )
    {
        v_circleCoords = vec2( -sqrt( 3.0 ), 0.0 );
        delta = vec4( 0, 0, 0, 0 );
    }
    else if( vertexIndex == 5.0 )
    {
        v_circleCoords = vec2( sqrt( 3.0 ), 0.0 );
        delta = vec4( 0, 0, 0, 0 );
    }
    else if( vertexIndex == 6.0 )
    {
        v_circleCoords = vec2( 0.0, 2.0 );
        delta = vec4( 0, 0, 0, 0 );
    }

    v_shaderParams[2] = pixelR;
    v_shaderParams[3] = pixelWidth;

    delta.x *= u_screenPixelSize.x;
    delta.y *= u_screenPixelSize.y;

    gl_Position = center + delta + adjust;
    v_color = a_color;
}


void main()
{
    float mode = a_shaderParams[0];

    v_shaderParams = a_shaderParams;

    float lineWidth = v_shaderParams.y;
    vec2 vs = v_shaderParams.zw;
    vec2 vp = vec2(-vs.y, vs.x);
    bool posture = abs( vs.x ) < abs(vs.y);

    if( mode == SHADER_LINE_A )
        computeLineCoords( posture,  -vs, vp,  vec2( -1, -1 ), vec2( -1, 0 ), lineWidth, false );
    else if( mode == SHADER_LINE_B )
        computeLineCoords( posture,  -vs, -vp, vec2( -1,  1 ), vec2(  1, 0 ), lineWidth, false );
    else if( mode == SHADER_LINE_C )
        computeLineCoords( posture,  vs, -vp,  vec2(  1,  1 ), vec2(  1, 0 ), lineWidth, true );
    else if( mode == SHADER_LINE_D )
        computeLineCoords( posture,  vs, -vp,  vec2( -1, -1 ), vec2(  1, 0 ), lineWidth, true );
    else if( mode == SHADER_LINE_E )
        computeLineCoords( posture,  vs, vp,   vec2( -1,  1 ), vec2( -1, 0 ), lineWidth, true );
    else if( mode == SHADER_LINE_F )
        computeLineCoords( posture,  -vs, vp,  vec2(  1,  1 ), vec2( -1, 0 ), lineWidth, false );
    else if( mode == SHADER_HOLE_WALL )
        computeHoleWallCoords( v_shaderParams.y, v_shaderParams.z, v_shaderParams.w );
    else if( mode == SHADER_FILLED_CIRCLE || mode == SHADER_STROKED_CIRCLE)
        computeCircleCoords( mode, v_shaderParams.y, v_shaderParams.z, v_shaderParams.w );
    else
    {
        gl_Position = u_mvpMatrix * a_position;
        v_color = a_color;
    }

    gl_Position.xy += u_antialiasingOffset;
}
"#;

/// The main fragment shader (`kicad_frag.glsl` → ES 3.00).
pub const KICAD_FRAG: &str = r#"#version 300 es
precision highp float;
precision highp int;

#define USE_MSDF

const float SHADER_FILLED_CIRCLE  = 2.0;
const float SHADER_STROKED_CIRCLE = 3.0;
const float SHADER_FONT           = 4.0;
const float SHADER_LINE_A         = 5.0;
const float SHADER_HOLE_WALL      = 11.0;

in vec4 v_shaderParams;
in vec2 v_circleCoords;
in vec4 v_color;
in vec2 v_texCoord;

uniform sampler2D u_fontTexture;
uniform float u_worldPixelSize;
uniform int u_fontTextureWidth;

out vec4 fragColor;

void filledCircle( vec2 aCoord )
{
    if( dot( aCoord, aCoord ) < 1.0 )
        fragColor = v_color;
    else
        discard;
}

float pixelSegDistance( vec2 aCoord )
{
    float aspect = v_shaderParams[1];
    float dist;
    vec2 v = vec2( 1.0 - ( aspect - abs( aCoord.s ) ), aCoord.t );

    if( v.x <= 0.0 )
    {
        dist = abs( aCoord.t );
    }
    else
    {
        dist = length( v );
    }

    return dist;
}

int isPixelInSegment( vec2 aCoord )
{
    return pixelSegDistance( aCoord ) <= 1.0 ? 1 : 0;
}

void strokedCircle( vec2 aCoord, float aRadius, float aWidth )
{
    float outerRadius = max( aRadius, 0.0 );
    float innerRadius = max( aRadius - aWidth, 0.0 );

    if( ( dot( aCoord, aCoord ) < 1.0 ) &&
        ( dot( aCoord, aCoord ) * ( outerRadius * outerRadius ) > innerRadius * innerRadius ) )
        fragColor = v_color;
    else
        discard;
}

void drawLine( vec2 aCoord )
{
    if( isPixelInSegment( aCoord ) != 0)
        fragColor = v_color;
    else
        discard;
}

#ifdef USE_MSDF
float median( vec3 v )
{
    return max( min( v.r, v.g ), min( max( v.r, v.g ), v.b ) );
}
#endif

void main()
{
    float mode = floor( v_shaderParams[0] + 0.5 );

    if( mode == SHADER_LINE_A )
    {
        drawLine( v_texCoord );
    }
    else if( mode == SHADER_FILLED_CIRCLE )
    {
        filledCircle( v_circleCoords );
    }
    else if( mode == SHADER_STROKED_CIRCLE )
    {
        strokedCircle( v_circleCoords, v_shaderParams[2], v_shaderParams[3] );
    }
    else if( mode == SHADER_HOLE_WALL )
    {
        strokedCircle( v_circleCoords, v_shaderParams[2], v_shaderParams[3] );
    }
    else if( mode == SHADER_FONT )
    {
        vec2 tex           = v_shaderParams.yz;
        float derivative   = length( dFdx( tex ) ) * float(u_fontTextureWidth) / 4.0;

#ifdef USE_MSDF
        float dist         = median( texture( u_fontTexture, tex ).rgb );
#else
        float dist         = texture( u_fontTexture, tex ).r;
#endif

        float alpha = smoothstep( 0.5 - derivative, 0.5 + derivative, dist ) * v_color.a;

        fragColor = vec4( v_color.rgb, alpha );
    }
    else
    {
        fragColor = v_color;
    }
}
"#;

// ---------------------------------------------------------------------------
// Fullscreen present blit (replaces `drawFullScreenQuad`/`draw_fullscreen_primitive`).
// A single VS/FS pair reused for buffer→buffer and buffer→screen presents.
// ---------------------------------------------------------------------------

pub const BLIT_VERT: &str = r#"#version 300 es
precision highp float;
in vec4 a_position;
in vec2 a_texcoord;
out vec2 v_texcoord;
void main()
{
    v_texcoord = a_texcoord;
    gl_Position = a_position;
}
"#;

pub const BLIT_FRAG: &str = r#"#version 300 es
precision highp float;
in vec2 v_texcoord;
uniform sampler2D u_tex;
out vec4 fragColor;
void main()
{
    fragColor = texture( u_tex, v_texcoord );
}
"#;

// ---------------------------------------------------------------------------
// XOR / difference (gerbview) shader (`xor_diff_*.glsl` → ES 3.00).
// Renders |src - dst| into the destination buffer.
// ---------------------------------------------------------------------------

pub const XOR_DIFF_VERT: &str = r#"#version 300 es
precision highp float;
in vec4 a_position;
in vec2 a_texcoord;
out vec2 v_texcoord;
void main()
{
    v_texcoord = a_texcoord;
    gl_Position = a_position;
}
"#;

pub const XOR_DIFF_FRAG: &str = r#"#version 300 es
precision highp float;
in vec2 v_texcoord;
uniform sampler2D srcTex;
uniform sampler2D dstTex;
out vec4 fragColor;
void main()
{
    vec4 srcColor = texture( srcTex, v_texcoord );
    vec4 dstColor = texture( dstTex, v_texcoord );
    vec3 diff = abs( srcColor.rgb - dstColor.rgb );
    float alpha = max( srcColor.a, dstColor.a );
    fragColor = vec4( diff, alpha );
}
"#;

// ---------------------------------------------------------------------------
// SMAA. The base header is copied verbatim from KiCad (GPL); the ES-3.00
// preamble injects the SMAA quality defines and `#define texture2D texture`
// (ES 3.00 dropped `texture2D`; the base only uses it behind its own sampling
// macros, so the one macro re-point makes the whole base compile). The tiny
// pass wrappers are translated inline (attribute/varying/gl_FragColor/
// gl_MultiTexCoord0/ftransform → ES 3.00). Browser-validated-only (no GPU here).
// ---------------------------------------------------------------------------

/// SMAA base header (verbatim KiCad `smaa_base.glsl`).
pub const SMAA_BASE: &str = include_str!("../shaders/smaa_base.glsl");

/// KiCad's custom SMAA quality preset (`antialiasing.cpp` — not a stock
/// `SMAA_PRESET_*`, tuned for high-contrast CAD).
pub const SMAA_QUALITY: &str = r#"
#define SMAA_THRESHOLD 0.005
#define SMAA_MAX_SEARCH_STEPS 1
#define SMAA_MAX_SEARCH_STEPS_DIAG 2
#define SMAA_LOCAL_CONTRAST_ADAPTATION_FACTOR 1.5
#define SMAA_CORNER_ROUNDING 0
"#;

fn smaa_preamble(include_vs: bool, include_ps: bool) -> String {
    format!(
        "#version 300 es\nprecision highp float;\nprecision highp int;\n\
         #define SMAA_GLSL_3\n#define texture2D texture\n\
         #define SMAA_INCLUDE_VS {}\n#define SMAA_INCLUDE_PS {}\n\
         uniform vec4 SMAA_RT_METRICS;\n",
        include_vs as i32, include_ps as i32
    )
}

/// SMAA edge-detection VS (pass 1) — translated `smaa_pass_1_vert.glsl`.
const SMAA_PASS1_VERT_BODY: &str = r#"
in vec4 a_position;
in vec2 a_texcoord;
out vec4 offset[3];
out vec2 texcoord;
void main()
{
    texcoord = a_texcoord;
    SMAAEdgeDetectionVS( texcoord, offset );
    gl_Position = a_position;
}
"#;

/// SMAA luma edge-detection FS (pass 1) — translated `smaa_pass_1_frag_luma.glsl`.
const SMAA_PASS1_FRAG_BODY: &str = r#"
in vec2 texcoord;
in vec4 offset[3];
uniform sampler2D colorTex;
out vec4 fragColor;
void main()
{
    fragColor = vec4( SMAALumaEdgeDetectionPS( texcoord, offset, colorTex ).xy, 0.0, 0.0 );
}
"#;

const SMAA_PASS2_VERT_BODY: &str = r#"
in vec4 a_position;
in vec2 a_texcoord;
out vec4 offset[3];
out vec2 texcoord;
out vec2 pixcoord;
void main()
{
    texcoord = a_texcoord;
    SMAABlendingWeightCalculationVS( texcoord, pixcoord, offset );
    gl_Position = a_position;
}
"#;

const SMAA_PASS2_FRAG_BODY: &str = r#"
in vec2 texcoord;
in vec2 pixcoord;
in vec4 offset[3];
uniform sampler2D edgesTex;
uniform sampler2D areaTex;
uniform sampler2D searchTex;
out vec4 fragColor;
void main()
{
    fragColor = SMAABlendingWeightCalculationPS( texcoord, pixcoord, offset, edgesTex, areaTex, searchTex, vec4(0.,0.,0.,0.) );
}
"#;

const SMAA_PASS3_VERT_BODY: &str = r#"
in vec4 a_position;
in vec2 a_texcoord;
out vec4 offset;
out vec2 texcoord;
void main()
{
    texcoord = a_texcoord;
    SMAANeighborhoodBlendingVS( texcoord, offset );
    gl_Position = a_position;
}
"#;

const SMAA_PASS3_FRAG_BODY: &str = r#"
in vec2 texcoord;
in vec4 offset;
uniform sampler2D colorTex;
uniform sampler2D blendTex;
out vec4 fragColor;
void main()
{
    fragColor = SMAANeighborhoodBlendingPS( texcoord, offset, colorTex, blendTex );
}
"#;

/// Assemble a full SMAA program source (preamble + quality + base + pass body).
pub fn smaa_source(pass: u8, vertex: bool) -> String {
    let body = match (pass, vertex) {
        (1, true) => SMAA_PASS1_VERT_BODY,
        (1, false) => SMAA_PASS1_FRAG_BODY,
        (2, true) => SMAA_PASS2_VERT_BODY,
        (2, false) => SMAA_PASS2_FRAG_BODY,
        (3, true) => SMAA_PASS3_VERT_BODY,
        (3, false) => SMAA_PASS3_FRAG_BODY,
        _ => panic!("invalid SMAA pass {pass}"),
    };
    let mut s = smaa_preamble(vertex, !vertex);
    s.push_str(SMAA_QUALITY);
    s.push_str(SMAA_BASE);
    s.push_str(body);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_es300(src: &str, what: &str) {
        assert!(src.starts_with("#version 300 es"), "{what}: missing ES 3.00 version");
        assert!(src.contains("precision "), "{what}: missing precision qualifier");
        // No GLSL 1.20 / desktop legacy tokens survived translation.
        assert!(!src.contains("gl_FragColor"), "{what}: leftover gl_FragColor");
        assert!(!src.contains("gl_FrontColor"), "{what}: leftover gl_FrontColor");
        assert!(!src.contains("ftransform"), "{what}: leftover ftransform");
        assert!(!src.contains("gl_ModelViewProjectionMatrix"), "{what}: leftover MVP builtin");
        // `attribute`/`varying` as declaration keywords must be gone.
        assert!(!src.contains("\nattribute "), "{what}: leftover attribute decl");
        assert!(!src.contains("\nvarying "), "{what}: leftover varying decl");
    }

    #[test]
    fn kicad_vert_translated() {
        assert_es300(KICAD_VERT, "kicad_vert");
        assert!(KICAD_VERT.contains("in vec4 a_position;"));
        assert!(KICAD_VERT.contains("in vec4 a_shaderParams;"));
        assert!(KICAD_VERT.contains("uniform mat4  u_mvpMatrix;"));
        assert!(KICAD_VERT.contains("out vec4 v_color;"));
        assert!(KICAD_VERT.contains("u_mvpMatrix * a_position"));
        // all five uniforms present
        for u in [
            U_WORLD_PIXEL_SIZE,
            U_SCREEN_PIXEL_SIZE,
            U_PIXEL_SIZE_MULTIPLIER,
            U_MIN_LINE_PIXEL_WIDTH,
            U_ANTIALIASING_OFFSET,
        ] {
            assert!(KICAD_VERT.contains(u), "vert missing uniform {u}");
        }
        // mode constants
        for m in ["SHADER_FILLED_CIRCLE  = 2.0", "SHADER_HOLE_WALL      = 11.0"] {
            assert!(KICAD_VERT.contains(m), "vert missing const {m}");
        }
        // the pixel-snap helpers survived
        assert!(KICAD_VERT.contains("float roundr( float f, float r )"));
        assert!(KICAD_VERT.contains("vec4 roundv( vec4 x, vec2 t)"));
        // ES 3.00 forbids implicit int→float: the `2 * pixelR` (float) term must
        // be `2.0 * pixelR` (browser-validated: SwiftShader/ANGLE reject the int).
        assert!(KICAD_VERT.contains("2.0 * pixelR"), "vert: int*float must be float for ES 3.00");
        assert!(!KICAD_VERT.contains("( 0, 2 * pixelR"), "vert: leftover int*float rejected by ES 3.00");
    }

    #[test]
    fn kicad_frag_translated() {
        assert_es300(KICAD_FRAG, "kicad_frag");
        assert!(KICAD_FRAG.contains("out vec4 fragColor;"));
        assert!(KICAD_FRAG.contains("#define USE_MSDF"));
        assert!(KICAD_FRAG.contains("median( texture( u_fontTexture, tex ).rgb )"));
        assert!(!KICAD_FRAG.contains("texture2D("), "frag: leftover texture2D");
        assert!(KICAD_FRAG.contains("float(u_fontTextureWidth)"), "frag: int must be cast for ES");
        // analytic-AA distance functions present
        assert!(KICAD_FRAG.contains("float pixelSegDistance( vec2 aCoord )"));
        assert!(KICAD_FRAG.contains("void strokedCircle( vec2 aCoord, float aRadius, float aWidth )"));
    }

    #[test]
    fn each_mode_branch_present_in_vert() {
        // one computeLineCoords call per LINE_A..F (6), plus hole-wall + circle.
        let n = KICAD_VERT.matches("computeLineCoords(").count();
        // 1 definition + 6 call sites
        assert_eq!(n, 7, "expected 6 line-mode call sites + 1 definition");
    }

    #[test]
    fn blit_and_xor_translated() {
        assert_es300(BLIT_VERT, "blit_vert");
        assert_es300(BLIT_FRAG, "blit_frag");
        assert_es300(XOR_DIFF_VERT, "xor_vert");
        assert_es300(XOR_DIFF_FRAG, "xor_frag");
        assert!(XOR_DIFF_FRAG.contains("abs( srcColor.rgb - dstColor.rgb )"));
    }

    #[test]
    fn smaa_assembly() {
        for pass in [1u8, 2, 3] {
            for vertex in [true, false] {
                let s = smaa_source(pass, vertex);
                assert!(s.starts_with("#version 300 es"), "smaa {pass} vs={vertex} version");
                assert!(s.contains("#define SMAA_GLSL_3"));
                assert!(s.contains("#define texture2D texture"));
                assert!(s.contains("SMAA_THRESHOLD 0.005"));
                assert!(s.contains("uniform vec4 SMAA_RT_METRICS;"));
                // base header symbol present
                assert!(s.contains("SMAAEdgeDetectionVS") || s.contains("SMAABlendingWeightCalculationVS")
                    || s.contains("SMAANeighborhoodBlendingVS") || s.contains("SMAALumaEdgeDetectionPS")
                    || s.contains("SMAABlendingWeightCalculationPS") || s.contains("SMAANeighborhoodBlendingPS"));
            }
        }
        // include-guard flags flip per stage
        assert!(smaa_source(1, true).contains("#define SMAA_INCLUDE_VS 1"));
        assert!(smaa_source(1, false).contains("#define SMAA_INCLUDE_PS 1"));
    }
}
