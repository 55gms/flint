//! The typed tag catalogue: `Tag`, `parse_tag` (raw `TagRecord` to `Tag`) and
//! `tag_name` (SWF 19 names for every tag code).
//!
//! Adding a tag: add its variant to `Tag`, its parser to a module under
//! `tags/`, and one arm to the `match` in `parse_tag`. Codes with no arm come
//! back as `Tag::Unknown`.

use crate::error::Result;
use crate::read::{Reader, SwfStr};
use crate::stream::TagRecord;
use crate::tags::button::Button;
use crate::tags::display::PlaceObject;
use crate::tags::shape::{MorphShape, Shape};
use crate::tags::text::{EditText, Font, Text};
use crate::tags::{bitmap, button, control, display, media, shape, text};
use crate::types::{ColorTransform, Rect, Rgb, SoundInfo};

/// One parsed tag. Borrowed data points into the `TagRecord` it came from.
#[derive(Debug, Clone, PartialEq)]
pub enum Tag<'a> {
    // ---- Control and metadata (Task 4) ----
    End,
    ShowFrame,
    SetBackgroundColor(Rgb),
    FrameLabel { name: SwfStr<'a>, anchor: bool },
    Protect,
    EnableDebugger,
    EnableDebugger2,
    ScriptLimits { max_recursion: u16, timeout_secs: u16 },
    SetTabIndex { depth: u16, index: u16 },
    FileAttributes {
        use_direct_blit: bool,
        use_gpu: bool,
        has_metadata: bool,
        is_as3: bool,
        use_network: bool,
    },
    ExportAssets(Vec<(u16, SwfStr<'a>)>),
    /// ImportAssets (57) and ImportAssets2 (71).
    ImportAssets { url: SwfStr<'a>, assets: Vec<(u16, SwfStr<'a>)> },
    SymbolClass(Vec<(u16, SwfStr<'a>)>),
    Metadata(SwfStr<'a>),
    DefineScalingGrid { id: u16, rect: Rect },
    DefineSceneAndFrameLabelData {
        scenes: Vec<(u32, SwfStr<'a>)>,
        labels: Vec<(u32, SwfStr<'a>)>,
    },
    DefineBinaryData { id: u16, data: &'a [u8] },
    ProductInfo,
    DebugId(&'a [u8]),
    EnableTelemetry,
    DoAction(&'a [u8]),
    DoInitAction { sprite_id: u16, actions: &'a [u8] },
    /// DoABC (72, no flags or name) and DoABC2 (82).
    DoAbc { lazy: bool, name: SwfStr<'a>, data: &'a [u8] },
    /// `tags` is a tag stream for `crate::stream::tag_records`.
    DefineSprite { id: u16, frame_count: u16, tags: &'a [u8] },

    // ---- Display list and buttons (Task 5) ----
    /// PlaceObject (4), PlaceObject2 (26), PlaceObject3 (70), PlaceObject4 (94).
    PlaceObject(PlaceObject<'a>),
    /// RemoveObject (5, with id) and RemoveObject2 (28, id `None`).
    RemoveObject { depth: u16, id: Option<u16> },
    /// DefineButton (7) and DefineButton2 (34).
    DefineButton(Button<'a>),
    DefineButtonCxform { id: u16, transform: ColorTransform },
    /// Sound id and SOUNDINFO for OverUpToIdle, IdleToOverUp,
    /// OverUpToOverDown and OverDownToOverUp; `None` for no sound.
    DefineButtonSound { id: u16, sounds: [Option<(u16, SoundInfo)>; 4] },

    // ---- Shapes, morph shapes and bitmaps (Task 6) ----
    /// DefineShape (2), DefineShape2 (22), DefineShape3 (32), DefineShape4 (83).
    DefineShape(Shape),
    /// DefineMorphShape (46) and DefineMorphShape2 (84).
    DefineMorphShape(MorphShape),
    /// JPEG data that uses the JPEGTables tag's encoding tables.
    DefineBits { id: u16, jpeg: &'a [u8] },
    JpegTables(&'a [u8]),
    /// A whole JPEG, PNG or GIF.
    DefineBitsJpeg2 { id: u16, data: &'a [u8] },
    /// DefineBitsJPEG3 (35) and DefineBitsJPEG4 (90, `deblock` set).
    DefineBitsJpeg3 {
        id: u16,
        data: &'a [u8],
        alpha_zlib: &'a [u8],
        deblock: Option<f32>,
    },
    /// DefineBitsLossless (20, version 1) and DefineBitsLossless2 (36,
    /// version 2). `palette_size` is the entry count, for format 3.
    DefineBitsLossless {
        version: u8,
        id: u16,
        format: u8,
        width: u16,
        height: u16,
        palette_size: Option<u16>,
        zlib_data: &'a [u8],
    },

    // ---- Text, fonts, sound and video (Task 7) ----
    /// DefineFont (10), DefineFont2 (48), DefineFont3 (75), DefineFont4 (91).
    DefineFont(Font<'a>),
    /// DefineFontInfo (13) and DefineFontInfo2 (62, `language` set).
    DefineFontInfo {
        version: u8,
        id: u16,
        name: SwfStr<'a>,
        flags: u8,
        language: Option<u8>,
        codes: Vec<u16>,
    },
    DefineFontAlignZones {
        id: u16,
        thickness: u8,
        zones: Vec<[(f32, f32); 2]>,
    },
    DefineFontName {
        id: u16,
        name: SwfStr<'a>,
        copyright: SwfStr<'a>,
    },
    /// DefineText (11) and DefineText2 (33).
    DefineText(Text),
    DefineEditText(EditText<'a>),
    CsmTextSettings {
        id: u16,
        use_flash_type: u8,
        grid_fit: u8,
        thickness: f32,
        sharpness: f32,
    },
    /// Format: 0 native-endian PCM, 1 ADPCM, 2 MP3, 3 little-endian PCM,
    /// 4-6 Nellymoser, 11 Speex. Rate: 0 5.5 kHz, 1 11, 2 22, 3 44.
    DefineSound {
        id: u16,
        format: u8,
        rate: u8,
        is_16bit: bool,
        stereo: bool,
        sample_count: u32,
        data: &'a [u8],
    },
    StartSound { id: u16, info: SoundInfo },
    StartSound2 { class_name: SwfStr<'a>, info: SoundInfo },
    /// SoundStreamHead (18) and SoundStreamHead2 (45).
    SoundStreamHead {
        version: u8,
        playback_rate: u8,
        playback_16bit: bool,
        playback_stereo: bool,
        format: u8,
        rate: u8,
        is_16bit: bool,
        stereo: bool,
        samples_per_block: u16,
        latency_seek: Option<i16>,
    },
    SoundStreamBlock(&'a [u8]),
    /// Codec: 2 Sorenson H.263, 3 screen video, 4 VP6, 5 VP6 alpha,
    /// 6 screen video 2.
    DefineVideoStream {
        id: u16,
        frames: u16,
        width: u16,
        height: u16,
        deblocking: u8,
        smoothing: bool,
        codec: u8,
    },
    VideoFrame { stream_id: u16, frame: u16, data: &'a [u8] },

    // ---- Not parsed (yet) ----
    Unknown { code: u16, data: &'a [u8] },
}

/// Parses one tag record. Returns the tag and the number of body bytes the
/// parser left unread (non-zero means the declared length was longer than
/// the content, which real SWFs do). A body shorter than its content is
/// `Err(SwfError::Eof)`.
pub fn parse_tag<'a>(rec: &'a TagRecord, version: u8) -> Result<(Tag<'a>, usize)> {
    let mut r = Reader::new(&rec.data, version);
    let r = &mut r;
    let tag = match rec.code {
        0 => Tag::End,
        1 => Tag::ShowFrame,
        9 => control::set_background_color(r)?,
        12 => Tag::DoAction(r.rest()),
        // Protect, EnableDebugger(2) and EnableTelemetry carry an optional
        // password hash; ProductInfo carries build numbers. None of it
        // matters to playback, so the body is consumed and dropped.
        24 => {
            r.rest();
            Tag::Protect
        }
        39 => control::define_sprite(r)?,
        41 => {
            r.rest();
            Tag::ProductInfo
        }
        43 => control::frame_label(r)?,
        56 => control::export_assets(r)?,
        57 => control::import_assets(r, false)?,
        58 => {
            r.rest();
            Tag::EnableDebugger
        }
        59 => control::do_init_action(r)?,
        63 => Tag::DebugId(r.rest()),
        64 => {
            r.rest();
            Tag::EnableDebugger2
        }
        65 => control::script_limits(r)?,
        66 => control::set_tab_index(r)?,
        69 => control::file_attributes(r)?,
        71 => control::import_assets(r, true)?,
        72 => control::do_abc(r)?,
        76 => control::symbol_class(r)?,
        77 => control::metadata(r)?,
        78 => control::define_scaling_grid(r)?,
        82 => control::do_abc2(r)?,
        86 => control::define_scene_and_frame_label_data(r)?,
        87 => control::define_binary_data(r)?,
        93 => {
            r.rest();
            Tag::EnableTelemetry
        }
        4 => display::place_object(r)?,
        5 => display::remove_object(r)?,
        7 => button::define_button(r)?,
        17 => button::define_button_sound(r)?,
        23 => button::define_button_cxform(r)?,
        26 => display::place_object_2_3_4(r, 2)?,
        28 => display::remove_object_2(r)?,
        34 => button::define_button_2(r)?,
        70 => display::place_object_2_3_4(r, 3)?,
        94 => display::place_object_2_3_4(r, 4)?,
        2 => shape::define_shape(r, 1)?,
        22 => shape::define_shape(r, 2)?,
        32 => shape::define_shape(r, 3)?,
        83 => shape::define_shape(r, 4)?,
        46 => shape::define_morph_shape(r, 1)?,
        84 => shape::define_morph_shape(r, 2)?,
        6 => bitmap::define_bits(r)?,
        8 => Tag::JpegTables(r.rest()),
        21 => bitmap::define_bits_jpeg2(r)?,
        35 => bitmap::define_bits_jpeg3(r, false)?,
        90 => bitmap::define_bits_jpeg3(r, true)?,
        20 => bitmap::define_bits_lossless(r, 1)?,
        36 => bitmap::define_bits_lossless(r, 2)?,
        10 => text::define_font(r)?,
        48 => text::define_font_2_3(r, 2)?,
        75 => text::define_font_2_3(r, 3)?,
        91 => text::define_font_4(r)?,
        13 => text::define_font_info(r, 1)?,
        62 => text::define_font_info(r, 2)?,
        73 => text::define_font_align_zones(r)?,
        88 => text::define_font_name(r)?,
        11 => text::define_text(r, 1)?,
        33 => text::define_text(r, 2)?,
        37 => text::define_edit_text(r)?,
        74 => text::csm_text_settings(r)?,
        14 => media::define_sound(r)?,
        15 => media::start_sound(r)?,
        89 => media::start_sound_2(r)?,
        18 => media::sound_stream_head(r, 1)?,
        45 => media::sound_stream_head(r, 2)?,
        19 => Tag::SoundStreamBlock(r.rest()),
        60 => media::define_video_stream(r)?,
        61 => media::video_frame(r)?,
        code => Tag::Unknown { code, data: r.rest() },
    };
    Ok((tag, r.remaining()))
}

/// The SWF 19 name of a tag code, including the undocumented and
/// pre-release codes Flash tools wrote. Unassigned codes give `"Unknown"`.
pub fn tag_name(code: u16) -> &'static str {
    match code {
        0 => "End",
        1 => "ShowFrame",
        2 => "DefineShape",
        3 => "FreeCharacter",
        4 => "PlaceObject",
        5 => "RemoveObject",
        6 => "DefineBits",
        7 => "DefineButton",
        8 => "JPEGTables",
        9 => "SetBackgroundColor",
        10 => "DefineFont",
        11 => "DefineText",
        12 => "DoAction",
        13 => "DefineFontInfo",
        14 => "DefineSound",
        15 => "StartSound",
        16 => "StopSound",
        17 => "DefineButtonSound",
        18 => "SoundStreamHead",
        19 => "SoundStreamBlock",
        20 => "DefineBitsLossless",
        21 => "DefineBitsJPEG2",
        22 => "DefineShape2",
        23 => "DefineButtonCxform",
        24 => "Protect",
        25 => "PathsArePostScript",
        26 => "PlaceObject2",
        28 => "RemoveObject2",
        29 => "SyncFrame",
        31 => "FreeAll",
        32 => "DefineShape3",
        33 => "DefineText2",
        34 => "DefineButton2",
        35 => "DefineBitsJPEG3",
        36 => "DefineBitsLossless2",
        37 => "DefineEditText",
        38 => "DefineVideo",
        39 => "DefineSprite",
        40 => "NameCharacter",
        41 => "ProductInfo",
        42 => "DefineTextFormat",
        43 => "FrameLabel",
        44 => "DefineBehavior",
        45 => "SoundStreamHead2",
        46 => "DefineMorphShape",
        47 => "GenerateFrame",
        48 => "DefineFont2",
        49 => "GeneratorCommand",
        50 => "DefineCommandObject",
        51 => "CharacterSet",
        52 => "ExternalFont",
        53 => "DefineFunction",
        54 => "PlaceFunction",
        55 => "GenTagObject",
        56 => "ExportAssets",
        57 => "ImportAssets",
        58 => "EnableDebugger",
        59 => "DoInitAction",
        60 => "DefineVideoStream",
        61 => "VideoFrame",
        62 => "DefineFontInfo2",
        63 => "DebugID",
        64 => "EnableDebugger2",
        65 => "ScriptLimits",
        66 => "SetTabIndex",
        // Pre-release codes for DefineShape4 and DefineMorphShape2.
        67 => "DefineShape4Beta",
        68 => "DefineMorphShape2Beta",
        69 => "FileAttributes",
        70 => "PlaceObject3",
        71 => "ImportAssets2",
        72 => "DoABC",
        73 => "DefineFontAlignZones",
        74 => "CSMTextSettings",
        75 => "DefineFont3",
        76 => "SymbolClass",
        77 => "Metadata",
        78 => "DefineScalingGrid",
        82 => "DoABC2",
        83 => "DefineShape4",
        84 => "DefineMorphShape2",
        86 => "DefineSceneAndFrameLabelData",
        87 => "DefineBinaryData",
        88 => "DefineFontName",
        89 => "StartSound2",
        90 => "DefineBitsJPEG4",
        91 => "DefineFont4",
        93 => "EnableTelemetry",
        94 => "PlaceObject4",
        // Marker written by some third-party tools.
        777 => "Reflex",
        // Scaleform GFx extension tags.
        1000 => "ExporterInfo",
        1001 => "DefineExternalImage",
        1002 => "FontTextureInfo",
        1003 => "DefineExternalGradient",
        1004 => "DefineGradientMap",
        1005 => "DefineCompactedFont",
        1006 => "DefineExternalSound",
        1007 => "DefineExternalStreamSound",
        1008 => "DefineSubImage",
        1009 => "DefineExternalImage2",
        // Flash Lite / authoring-time pointer to an external bitmap.
        1023 => "DefineBitsPtr",
        _ => "Unknown",
    }
}
