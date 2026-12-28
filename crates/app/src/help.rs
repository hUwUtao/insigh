//! Centralized Help Wiki & zero-delay, harmonious tooltip overlay for Insigh.
//!
//! Every logical panel, timeline lane, meter, 20-rule scorecard dot, and control
//! registers its bounding [`Rect`] with a [`HelpTopic`]. When Help Mode (`?`) is
//! toggled ON (session-only), hovering any registered region immediately renders
//! a structured card (Category + Title + Live Badge, plain-English explanation,
//! and an amusing studio quip) while avoiding viewport edges and active crosshair
//! readouts. When Help Mode is OFF, all registration calls are zero-cost no-ops.

use insigh_gfx::{Color, Draw, Rect, Vec2};
use insigh_lint::{CheckStatus, RuleCategory, RuleId};
use std::borrow::Cow;

/// Static wiki entry for any panel, control, or lint rule in Insigh.
#[derive(Clone, Copy, Debug)]
pub struct WikiEntry {
    /// Short section tag shown in the tooltip header.
    pub category: &'static str,
    /// Human-readable title.
    pub title: &'static str,
    /// Clear audio-engineering explanation.
    pub summary: &'static str,
    /// Default amusing studio quip (can be overridden by live-reactive context).
    pub quip: &'static str,
}

/// Every inspectable logical panel, lane, meter, rule, and control in the UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HelpTopic {
    // --- Top Bar ---
    BrandLogo,
    TabStory,
    TabSpec,
    Tab2D,
    TabBoth,
    Tab3D,
    LinkBadge,
    StreamStatus,
    KeyToggle,
    HelpToggle,
    CfgToggle,

    // --- Primary Views & Logical Panels ---
    SpecPlot,
    Spectrogram2DPlot,
    BothSpectrumPanel,
    BothPianoStrip,
    BothWaterfallPanel,
    Spectrogram3DPlot,

    // --- 3D Navigation Bar ---
    CamIso,
    CamTop,
    CamFront,
    CamSide,
    CamMeshQuality,
    CamFreqScale,
    CamPalette,

    // --- STORY Toolbar ---
    StoryWin15s,
    StoryWin30s,
    StoryWin2m,
    StoryWinAll,
    StoryDelivery,
    StoryReference,
    StoryLiveClock,
    StoryExportJson,
    StoryReset,

    // --- STORY Logical Panels & Lanes ---
    StorySectionStrip,
    StoryWaveLane,
    StoryLoudnessLane,
    StoryPsrLane,
    StoryTimbreLane,
    StoryStereoLane,
    StoryFindingsTab,
    StoryNarrativeTab,
    StoryDrawerPanel,
    StoryRuleCategory(RuleCategory),

    // --- STORY Right Rail Panels ---
    StoryRailLoudness,
    StoryRailEqGuide,
    StoryRailScorecard,
    StoryRailVectorscope,
    StoryRailCorrFull,
    StoryRailCorrLow,

    // --- Standard Right Rail Panels ---
    RailLoudnessPanel,
    RailSparklinePanel,
    RailLevelMetersPanel,
    RailVectorscopePanel,
    RailCorrelationBar,

    // --- CFG Popover ---
    CfgPopoverPanel,
    CfgTabLint,
    CfgTabSpec,
    CfgTabView,
    CfgDelivery,
    CfgReference,
    CfgLinkRole,
    CfgSlaveMode,
    CfgMatchStrength,
    CfgMeterTarget,
    CfgExportJson,
    CfgReset,
    CfgTransformMode,
    CfgAnalysisMode,
    CfgFftSize,
    CfgWindowKind,
    CfgFreqScale,
    CfgDecayRate,
    CfgToneOverlay,
    CfgPalette,
    CfgChartSmooth,
    CfgMeshQuality,
    CfgWireframe,
    CfgGrid,
    CfgGainDown,
    CfgGainUp,
    CfgPause,
    CfgResetView,

    // --- 20 Mastering Lint Rules ---
    LintRule(RuleId),
}

/// Look up the centralized wiki entry for any [`HelpTopic`].
pub fn wiki(topic: HelpTopic) -> WikiEntry {
    match topic {
        // --- Top Bar ---
        HelpTopic::BrandLogo => WikiEntry {
            category: "INSIGH",
            title: "You will get disappointed in a sigh. Haha got it?",
            summary: "Zero-latency, bit-exact passthrough audio analyzer.",
            quip: "Zero latency, full damage to your mix.",
        },
        HelpTopic::TabStory => WikiEntry {
            category: "VIEW",
            title: "STORY Timeline & Linter",
            summary: "Scrolling multi-lane mastering checkup: waveform, M/S/I loudness, PSR dynamics, timbre, stereo correlation, and 20-rule linter.",
            quip: "Is ozone in the room with us?",
        },
        HelpTopic::TabSpec => WikiEntry {
            category: "VIEW",
            title: "SPEC Spectrum Analyzer",
            summary: "Real-time spline-smoothed frequency analyzer with peak hold, optional tonal reference band, and linked pre-chain ghost curve.",
            quip: "Yup, that giant hump at 250 Hz is why it sounds boxy.",
        },
        HelpTopic::Tab2D => WikiEntry {
            category: "VIEW",
            title: "2D Scrolling Spectrogram",
            summary: "GPU ring-texture time-frequency heatmap. Bright streaks reveal sustained resonances, hi-hat fizz, and sub rumble.",
            quip: "Ok it is that 60hz hum orsth.",
        },
        HelpTopic::TabBoth => WikiEntry {
            category: "VIEW",
            title: "BOTH Unified View",
            summary: "Spectrum on top, piano/frequency ruler in the middle, and waterfall spectrogram below sharing one exact horizontal axis.",
            quip: "Peak neurodivergent producer setup: curve AND waterfall.",
        },
        HelpTopic::Tab3D => WikiEntry {
            category: "VIEW",
            title: "3D Heightfield Spectrogram",
            summary: "Shaded 3D frequency-time terrain with full 360-degree orbit, pan, and zoom. Great for spotting transient walls vs. decay tails.",
            quip: "Show this to the client and suddenly you can charge mastering rates.",
        },
        HelpTopic::LinkBadge => WikiEntry {
            category: "MULTI-INSTANCE",
            title: "Instance Link Role",
            summary: "SOLO: standalone. MAIN: receives pre-chain ghost spectrum and broadcasts EQ corrections. SLAVE: taps pre-chain or applies Match EQ.",
            quip: "L-click next, R-click prev. Instant pre/post A/B without guessing.",
        },
        HelpTopic::StreamStatus => WikiEntry {
            category: "AUDIO STREAM",
            title: "Active Format & Sample Rate",
            summary: "Shows detected channel layout (Mono, Stereo, 5.1/7.1/8.1, Ambisonics FOA/SOA/TOA), channel count, and host sample rate.",
            quip: "You only have two ears...",
        },
        HelpTopic::KeyToggle => WikiEntry {
            category: "KEYCAPS",
            title: "Show Keyboard Shortcuts",
            summary: "Toggles keycap badges on every visible button. Right-click (or press K) for the full shortcut cheat sheet. Hold Alt to peek.",
            quip: "You still have some space.",
        },
        HelpTopic::HelpToggle => WikiEntry {
            category: "HELP MODE",
            title: "Instant Wiki Guide: ON",
            summary: "Hover any panel, lane, meter, scorecard dot, or button for immediate explanations and live tips. Click ? again to hide.",
            quip: "Where is my PDF? Screw the PDF.",
        },
        HelpTopic::CfgToggle => WikiEntry {
            category: "SETTINGS",
            title: "Configuration",
            summary: "Shows the session configs. View configs are saved as user preference.",
            quip: "Neatly hidden so your master bus doesn't look like a Boeing cockpit.",
        },

        // --- Primary Views & Logical Panels ---
        HelpTopic::SpecPlot => WikiEntry {
            category: "PANEL / SPEC",
            title: "Frequency Spectrum Plot",
            summary: "Magnitude (dB) vs. frequency with peak-hold line. Green band = tonal reference (+/-3 dB). Purple ghost = linked Slave pre-chain.",
            quip: "Looks like a good blob idk.",
        },
        HelpTopic::Spectrogram2DPlot => WikiEntry {
            category: "PANEL / 2D",
            title: "2D Waterfall Spectrogram",
            summary: "Newest audio enters at the top/bottom edge and scrolls smoothly through time. Color intensity maps directly to bin energy.",
            quip: "Vertical = transients. Horizontal = something is ringing bro.",
        },
        HelpTopic::BothSpectrumPanel => WikiEntry {
            category: "PANEL / BOTH",
            title: "Aligned Spectrum (Top)",
            summary: "Live spline-smoothed magnitude curve locked pixel-for-pixel to the piano strip and waterfall below.",
            quip: "Same X-axis as the waterfall so you stop squinting.",
        },
        HelpTopic::BothPianoStrip => WikiEntry {
            category: "PANEL / BOTH",
            title: "Musical Pitch & Frequency Ruler",
            summary: "Piano-key reference strip (C notes ticked) aligned with frequency labels so you can read resonances in musical notes.",
            quip: "Finally know if your 808 is actually in key (spoiler: it's C#).",
        },
        HelpTopic::BothWaterfallPanel => WikiEntry {
            category: "PANEL / BOTH",
            title: "Aligned Spectral Stream (Bottom)",
            summary: "Scrolling 2D spectrogram sharing the exact frequency mapping of the spectrum above.",
            quip: "Watch your Valhalla Supermassive tail eat the entire next bar.",
        },
        HelpTopic::Spectrogram3DPlot => WikiEntry {
            category: "PANEL / 3D",
            title: "3D Heightfield Viewport",
            summary: "Left-drag to orbit 360 degrees, Right/Middle-drag to pan, and mouse wheel to zoom smoothly in or out.",
            quip: "100% certified 'yo what plugin is that' bait on YouTube.",
        },

        // --- 3D Nav Controls ---
        HelpTopic::CamIso => WikiEntry {
            category: "3D NAV",
            title: "Isometric Camera Preset",
            summary: "Snaps the 3D heightfield to the balanced 3/4 perspective view.",
            quip: "Default YouTube thumbnail angle.",
        },
        HelpTopic::CamTop => WikiEntry {
            category: "3D NAV",
            title: "Top-Down Camera Preset",
            summary: "Looks straight down onto the frequency/time plane like a shaded relief map.",
            quip: "Is the headroom in the room with us?",
        },
        HelpTopic::CamFront => WikiEntry {
            category: "3D NAV",
            title: "Front Camera Preset",
            summary: "Low-angle front perspective emphasizing peak silhouettes across frequency.",
            quip: "Your kick drum looks like Mount Fuji.",
        },
        HelpTopic::CamSide => WikiEntry {
            category: "3D NAV",
            title: "Side Camera Preset",
            summary: "Side profile highlighting loudness envelope and decay over time.",
            quip: "See if your reverb tail ever actually shuts up.",
        },
        HelpTopic::CamMeshQuality => WikiEntry {
            category: "3D NAV",
            title: "3D Mesh Resolution",
            summary: "Cycles grid density (LOW 48x28 to ULTRA 192x108). Left-click up, right-click down.",
            quip: "If you can run the DAW then why not?",
        },
        HelpTopic::CamFreqScale => WikiEntry {
            category: "3D NAV",
            title: "Frequency Axis Scale",
            summary: "Toggles Logarithmic (musical octaves) vs. Linear (even Hz spacing for harmonic/aliasing inspection).",
            quip: "LOG for mixing, LIN for catching aliasing from that free saturation plugin.",
        },
        HelpTopic::CamPalette => WikiEntry {
            category: "3D NAV",
            title: "Color Palette",
            summary: "Cycles Inferno, Cyan, Viridis, Plasma, and Mono color maps across spectrum, 2D, 3D, and timbre lanes.",
            quip: "Inferno for dubstep energy, Cyan for 'trust me I'm a mastering engineer' (or a slopper).",
        },

        // --- STORY Toolbar ---
        HelpTopic::StoryWin15s => WikiEntry {
            category: "TIMELINE",
            title: "15-Second Live Window",
            summary: "Shows the most recent 15 seconds scrolling right-to-left at high detail. Scroll wheel over lanes for custom zoom.",
            quip: "Close enough to watch your limiter beg for mercy.",
        },
        HelpTopic::StoryWin30s => WikiEntry {
            category: "TIMELINE",
            title: "30-Second Window",
            summary: "Shows the last 30 seconds - ideal for watching a full verse-to-chorus transition.",
            quip: "Check if the drop actually hits or just gets quieter.",
        },
        HelpTopic::StoryWin2m => WikiEntry {
            category: "TIMELINE",
            title: "2-Minute Window",
            summary: "Wide 2-minute macro view for comparing energy arcs and loudness creep across sections.",
            quip: "See if the second chorus actually has more energy than the intro.",
        },
        HelpTopic::StoryWinAll => WikiEntry {
            category: "TIMELINE",
            title: "Fit Entire Take",
            summary: "Fits the whole recorded take into the viewport from 0:00 to now.",
            quip: "The whole track as one SoundCloud waveform (hopefully not a brick).",
        },
        HelpTopic::StoryDelivery => WikiEntry {
            category: "LINT PROFILE",
            title: "Delivery Target Profile",
            summary: "Sets LUFS target, true-peak ceiling, and dynamics rules for your destination (Spotify, Apple, YouTube, Club, Vinyl, Broadcast).",
            quip: "Yes, the -14 LUFS Spotify police are in here. Also Club & Vinyl.",
        },
        HelpTopic::StoryReference => WikiEntry {
            category: "LINT PROFILE",
            title: "Tonal Reference Curve",
            summary: "Chooses the target spectral tilt & 6-band balance curve (Commercial, Modern, Warm, Acoustic) used by EQ Guide and tonal rules.",
            quip: "Like Tonal Balance Control without selling a kidney.",
        },
        HelpTopic::StoryLiveClock => WikiEntry {
            category: "TRANSPORT",
            title: "Take Clock & Live Status",
            summary: "Elapsed duration of the current analysis take. Starts fresh on DAW transport Play edge or RST. Pause in CFG to drag-pan.",
            quip: "Auto-resets when you hit Play so you don't mix takes at 3 AM.",
        },
        HelpTopic::StoryExportJson => WikiEntry {
            category: "EXPORT",
            title: "Export JSON Report",
            summary: "Writes the full insigh.report/1 JSON (summary, 20-rule scorecard, findings, sections, and timeline) to the Insigh cache folder.",
            quip: "Yo claud pls tell me whats this plugin abt.",
        },
        HelpTopic::StoryReset => WikiEntry {
            category: "TRANSPORT",
            title: "Reset / New Take",
            summary: "Clears integrated loudness, timeline history, peak holds, and lint findings to begin a clean pass.",
            quip: "Scrubs all the gauges idk.",
        },

        // --- STORY Logical Panels & Lanes ---
        HelpTopic::StorySectionStrip => WikiEntry {
            category: "STORY LANE",
            title: "Auto-Detected Sections",
            summary: "Segments your track by energy tier: Quiet (blue), Build (teal), Full (gold), and Peak (red) to verify macro-dynamic contrast.",
            quip: "All red, check ur wires.",
        },
        HelpTopic::StoryWaveLane => WikiEntry {
            category: "STORY LANE",
            title: "Waveform & Defect Ticks",
            summary: "Peak halo + dense body ribbon. Vertical red ticks mark clips or true-peak overs; amber ticks mark discontinuity clicks.",
            quip: "Red bars = clipping bro. Scroll to zoom, pause to scrub.",
        },
        HelpTopic::StoryLoudnessLane => WikiEntry {
            category: "STORY LANE",
            title: "LUFS Loudness Lane (M / S / I)",
            summary: "Momentary (faint, 400 ms), Short-Term (bold cyan, 3 s), Integrated (gold), and delivery target line (amber).",
            quip: "Inb4 'my mix sounds quiet on Spotify' - watch the target line.",
        },
        HelpTopic::StoryPsrLane => WikiEntry {
            category: "STORY LANE",
            title: "PSR Micro-Dynamics Lane",
            summary: "Peak-to-Short-Term Loudness Ratio (dB). >12 open, 8-12 punchy, 6-8 dense amber zone, <6 red crushed zone.",
            quip: "PSR < 6 = certified Sosig Fattener + 3x OTT on the master.",
        },
        HelpTopic::StoryTimbreLane => WikiEntry {
            category: "STORY LANE",
            title: "Timbre / Spectral Centroid",
            summary: "Tracks perceived brightness over time (120 Hz warm/dark at bottom to 8 kHz bright/airy at top).",
            quip: "If this spikes on the hi-hats, your 8 kHz is doing ear surgery.",
        },
        HelpTopic::StoryStereoLane => WikiEntry {
            category: "STORY LANE",
            title: "Stereo Correlation (Full & Low)",
            summary: "Green = full-band phase correlation; amber = sub/bass (<150 Hz). +1 is mono, 0 is wide, below 0 (red zone) cancels in mono.",
            quip: "Did you put Haas / Dimension Expander on the 808? We can see it.",
        },
        HelpTopic::StoryFindingsTab => WikiEntry {
            category: "DRAWER",
            title: "Findings List Tab",
            summary: "Shows timestamped lint findings grouped into 5 collapsible categories. Click a category header to expand; hover an item to highlight it on the timeline.",
            quip: "F = actually broken, W = probably fix, I = just vibing.",
        },
        HelpTopic::StoryNarrativeTab => WikiEntry {
            category: "DRAWER",
            title: "Story Narrative Tab",
            summary: "Plain-English chronological summary of your mix's arrangement, loudness arc, and notable events.",
            quip: "Reads like that one brutally honest guy in the Discord feedback channel.",
        },
        HelpTopic::StoryDrawerPanel => WikiEntry {
            category: "PANEL / DRAWER",
            title: "Findings & Story Inspector",
            summary: "Scroll with the mouse wheel. Hover any row to light up its exact time window across all 5 timeline lanes above.",
            quip: "Hover a row to spotlight the exact crime scene on the timeline.",
        },
        HelpTopic::StoryRuleCategory(cat) => match cat {
            RuleCategory::Loud => WikiEntry {
                category: "CATEGORY",
                title: "Loudness & Peak Rules",
                summary: "Checks integrated LUFS vs. delivery target, true-peak ceiling, flat-top clipping, and upward normalization headroom.",
                quip: "Click to toggle. Home of the -14 LUFS debate.",
            },
            RuleCategory::Dyn => WikiEntry {
                category: "CATEGORY",
                title: "Dynamics Rules",
                summary: "Checks short-term PSR, program PLR / DR score, macro LRA contrast, and brickwall limiter plateaus.",
                quip: "Click to toggle. Did you over-compress it? Let's find out.",
            },
            RuleCategory::Tone => WikiEntry {
                category: "CATEGORY",
                title: "Tonal Balance Rules",
                summary: "Checks 6-band LTAS balance, spectral tilt, narrow persistent resonances, subsonic rumble, and lossy band-limiting.",
                quip: "Click to toggle. Mud, harshness, and suspicious 16k MP3 cliffs.",
            },
            RuleCategory::Stereo => WikiEntry {
                category: "CATEGORY",
                title: "Stereo & Phase Rules",
                summary: "Checks full-band mono fold-down loss, low-end (<150 Hz) mono solidity, and long-term L/R balance.",
                quip: "Click to toggle. Mono check before the club PA humbles you.",
            },
            RuleCategory::Integ => WikiEntry {
                category: "CATEGORY",
                title: "Signal Integrity Rules",
                summary: "Checks DC offset, effective bit depth / noise floor, discontinuity clicks, and abrupt dropouts or cut edges.",
                quip: "Click to toggle. DC offset, clicks, and bounce glitches.",
            },
        },

        // --- STORY Right Rail Panels ---
        HelpTopic::StoryRailLoudness => WikiEntry {
            category: "RAIL / LOUDNESS",
            title: "Integrated Loudness & Norm Gain",
            summary: "Integrated LUFS (I), predicted platform normalization shift (+/- dB), max True Peak (TP), TT-DR score, and Loudness Range (LRA).",
            quip: "Spotify turning you down -6 dB is a rite of passage.",
        },
        HelpTopic::StoryRailEqGuide => WikiEntry {
            category: "RAIL / EQ GUIDE",
            title: "6-Band Actionable EQ Guide",
            summary: "Suggested dB moves (SUB, BASS, LMID, MID, PRES, AIR) to nudge your mix toward the selected Reference profile, plus measured Tilt (dB/oct).",
            quip: "Basically 'just put another Pro-Q on it' with actual numbers.",
        },
        HelpTopic::StoryRailScorecard => WikiEntry {
            category: "RAIL / SCORECARD",
            title: "20-Rule Mastering Scorecard",
            summary: "At-a-glance status matrix for all 20 mastering checks: Green = Pass, Cyan = Info, Amber = Warn, Red = Fail.",
            quip: "20 green dots = you are legally allowed to export now.",
        },
        HelpTopic::StoryRailVectorscope => WikiEntry {
            category: "RAIL / STEREO",
            title: "Stereo Vectorscope",
            summary: "Lissajous phase plot. Vertical = mono center, wide cloud = lush stereo, horizontal smear = out-of-phase energy.",
            quip: "Vertical = mono, ball = wide, flat horizontal = phase crime.",
        },
        HelpTopic::StoryRailCorrFull => WikiEntry {
            category: "RAIL / STEREO",
            title: "Full-Band Phase Correlation",
            summary: "Measures L/R similarity from -1.0 (inverted) to +1.0 (mono). Healthy stereo mixes typically sit between +0.3 and +0.9.",
            quip: "Below 0 = your lead vanishes on a JBL Flip.",
        },
        HelpTopic::StoryRailCorrLow => WikiEntry {
            category: "RAIL / STEREO",
            title: "Low-End (<150 Hz) Correlation",
            summary: "Phase correlation isolated below 150 Hz. Sub and bass should stay near +0.8 to +1.0 for tight club & vinyl translation.",
            quip: "Mono the sub bro. Every mixing YouTuber ever was right.",
        },

        // --- Standard Right Rail Panels ---
        HelpTopic::RailLoudnessPanel => WikiEntry {
            category: "RAIL / LOUDNESS",
            title: "EBU R128 / BS.1770 Loudness",
            summary: "I = Integrated program LUFS, M = Momentary (400 ms), S = Short-Term (3 s), LRA = Loudness Range (LU), TP = True Peak (dBTP).",
            quip: "The exact stats you screenshot to prove you 'know mastering'.",
        },
        HelpTopic::RailSparklinePanel => WikiEntry {
            category: "RAIL / LOUDNESS",
            title: "Short-Term Loudness History",
            summary: "Scrolling sparkline of 3-second Short-Term LUFS plotted against the amber Meter Target line (configurable in CFG -> LINT).",
            quip: "Watch your chorus slam straight past the gold line.",
        },
        HelpTopic::RailLevelMetersPanel => WikiEntry {
            category: "RAIL / METERS",
            title: "Multi-Channel Peak & RMS Meters",
            summary: "Bars show per-channel sample peak (green -> amber -> red); white ticks mark RMS body. Automatically adapts from Mono to 16ch TOA.",
            quip: "If you ain't redlining, you ain't headlining (please don't).",
        },
        HelpTopic::RailVectorscopePanel => WikiEntry {
            category: "RAIL / STEREO",
            title: "Phosphor Vectorscope",
            summary: "Real-time stereo / Ambisonics spatial cloud. Vertical spine = centered mono; diagonal tilt = L/R lean; horizontal = anti-phase.",
            quip: "Stare at the green squiggle at 3 AM until the mix makes sense.",
        },
        HelpTopic::RailCorrelationBar => WikiEntry {
            category: "RAIL / STEREO",
            title: "Correlation & Stereo Width",
            summary: "Phase correlation (-1..+1) plus estimated stereo width percentage (or IEM badge in Ambisonics mode).",
            quip: "200% stereo width on Ozone Imager? Bold strategy.",
        },

        // --- CFG Popover ---
        HelpTopic::CfgPopoverPanel => WikiEntry {
            category: "CFG POPOVER",
            title: "Configuration Drawer",
            summary: "Left-click cycles forward, right-click cycles backward on every selector. Click CFG- to tuck it away.",
            quip: "Right-click goes backward so you don't cycle past Spotify 3 times.",
        },
        HelpTopic::CfgTabLint => WikiEntry {
            category: "CFG TAB",
            title: "LINT & Link Settings",
            summary: "Delivery profile, tonal reference, multi-instance Main/Slave link, EQ Match strength, meter target, export, and reset.",
            quip: "Where you tell the linter whether this is Spotify or a 2 AM rave.",
        },
        HelpTopic::CfgTabSpec => WikiEntry {
            category: "CFG TAB",
            title: "Spectral Analysis Settings",
            summary: "Choose transform math (STFT/CQT/PSD/HARM), channel mix, FFT size, window function, axis scale, decay, and tone overlay.",
            quip: "DSP nerd zone. SPAN users will feel right at home.",
        },
        HelpTopic::CfgTabView => WikiEntry {
            category: "CFG TAB",
            title: "Visual & 3D Settings",
            summary: "Color palette, curve smoothing, 3D mesh resolution, wireframe/grid toggles, 3D height gain, pause, and some utility buttons.",
            quip: "Pure vibes, palettes, and 3D flex settings.",
        },
        HelpTopic::CfgDelivery => WikiEntry {
            category: "CFG / LINT",
            title: "Delivery Profile",
            summary: "Selects loudness target, true-peak ceiling, and dynamics thresholds for Spotify, Apple, YouTube, Club, Vinyl, or Broadcast.",
            quip: "Spotify -14, Live -7, Broadcast -23... pick your poison.",
        },
        HelpTopic::CfgReference => WikiEntry {
            category: "CFG / LINT",
            title: "Tonal Reference Curve",
            summary: "Sets the target tilt & 6-band tonal balance curve used by both the STORY EQ Guide and the SPEC green overlay.",
            quip: "Reference track without buying a 10-track splice pack.",
        },
        HelpTopic::CfgLinkRole => WikiEntry {
            category: "CFG / LINT",
            title: "Multi-Instance Link Role",
            summary: "Pair a SLAVE instance pre-mastering with a MAIN instance post-chain to compare ghost spectra or auto-apply Match EQ.",
            quip: "Ok actually you don't have to EQ, or maybe...",
        },
        HelpTopic::CfgSlaveMode => WikiEntry {
            category: "CFG / LINT",
            title: "Slave Operating Mode",
            summary: "EQ MATCH applies gentle corrective EQ from MAIN; PRE TAP stays transparent and only streams pre-chain spectrum to MAIN.",
            quip: "EQ MATCH = auto-tilt fix. PRE TAP = pure before/after ghost curve.",
        },
        HelpTopic::CfgMatchStrength => WikiEntry {
            category: "CFG / LINT",
            title: "Slave EQ Match Strength",
            summary: "Scales the Slave Match EQ correction from 0% (bypass) to 100% (full curve) in 25% steps.",
            quip: "100% is full send; 25-50% is 'I still have taste'.",
        },
        HelpTopic::CfgMeterTarget => WikiEntry {
            category: "CFG / LINT",
            title: "Right-Rail Meter Target",
            summary: "Moves the amber reference line on the non-STORY loudness sparkline (EBU -23, Streaming -14, ATSC -24).",
            quip: "Just moves the gold line on the sparkline. No audio touched.",
        },
        HelpTopic::CfgExportJson => WikiEntry {
            category: "CFG / LINT",
            title: "Export JSON Report",
            summary: "Saves the complete mastering report to the Insigh cache directory.",
            quip: "Save receipts for mix_v14_FINAL_MASTER_REVISED3.wav.",
        },
        HelpTopic::CfgReset => WikiEntry {
            category: "CFG / LINT",
            title: "Reset Analysis Take",
            summary: "Resets integrated loudness, peak holds, and the STORY timeline.",
            quip: "Nukes the current take so you can pretend that clip never happened.",
        },
        HelpTopic::CfgTransformMode => WikiEntry {
            category: "CFG / SPEC",
            title: "Spectral Transform Algorithm",
            summary: "STFT: classic FFT. CQT: musical constant-Q resolution. PSD: power spectral density. HARM: harmonic emphasis.",
            quip: "CQT for reading 808 notes, STFT for classic SPAN muscle memory.",
        },
        HelpTopic::CfgAnalysisMode => WikiEntry {
            category: "CFG / SPEC",
            title: "Channel Downmix Mode",
            summary: "MONO sums L+R, MID shows center only, SIDE isolates stereo difference, PEAK holds the hottest channel per bin.",
            quip: "Switch to SIDE and watch all that sneaky stereo mud appear.",
        },
        HelpTopic::CfgFftSize => WikiEntry {
            category: "CFG / SPEC",
            title: "FFT Window Size",
            summary: "Larger FFT (8192-32768) gives razor-sharp bass resolution at slower response; 2048-4096 reacts faster to transients.",
            quip: "32768 = see every sub Hz, wait 3 business days for it to move.",
        },
        HelpTopic::CfgWindowKind => WikiEntry {
            category: "CFG / SPEC",
            title: "FFT Window Function",
            summary: "Hann/Hamming: balanced. Blackman-Harris: ultra-low sidelobes for dynamic range. Flat-Top: exact peak amplitude accuracy.",
            quip: "Hann = daily driver. Blackman-Harris = 'I read DSP papers'.",
        },
        HelpTopic::CfgFreqScale => WikiEntry {
            category: "CFG / SPEC",
            title: "Frequency Axis Scale",
            summary: "LOG spreads musical octaves evenly; LIN spaces Hz linearly so high-frequency harmonics and aliasing stand out.",
            quip: "LIN is how you catch 19 kHz aliasing from sketchy freeware.",
        },
        HelpTopic::CfgDecayRate => WikiEntry {
            category: "CFG / SPEC",
            title: "Spectrum Decay Rate",
            summary: "Controls how fast spectrum bars and peak holds fall back down (Fast, Medium, Slow, Very Slow).",
            quip: "Slow decay = basically SPAN's 'Mastering' preset.",
        },
        HelpTopic::CfgToneOverlay => WikiEntry {
            category: "CFG / SPEC",
            title: "Tonal Reference Overlay",
            summary: "Shows or hides the green reference tilt line and +/-3 dB target corridor directly inside the SPEC view.",
            quip: "Green corridor = stay inside the lines and nobody gets hurt.",
        },
        HelpTopic::CfgPalette => WikiEntry {
            category: "CFG / VIEW",
            title: "Visualization Palette",
            summary: "Switches the color gradient used across SPEC, 2D, BOTH, 3D, and the STORY Timbre lane.",
            quip: "Inferno = heat, Viridis = science Twitter, Mono = brutalist.",
        },
        HelpTopic::CfgChartSmooth => WikiEntry {
            category: "CFG / VIEW",
            title: "Curve Visual Smoothing",
            summary: "FAST: raw bins. SMOOTH: light Catmull-Rom spline. SILKY: multi-pass visual smoothing for effortless tonal reading.",
            quip: "SILKY = Instagram reels mode. FAST = raw unfiltered truth.",
        },
        HelpTopic::CfgMeshQuality => WikiEntry {
            category: "CFG / VIEW",
            title: "3D Mesh Quality",
            summary: "Controls vertex density of the 3D heightfield surface (LOW, MED, HIGH, ULTRA).",
            quip: "ULTRA if you have a GPU; LOW if you're on a 2015 MacBook Air.",
        },
        HelpTopic::CfgWireframe => WikiEntry {
            category: "CFG / VIEW",
            title: "3D Ridge Wireframe",
            summary: "Overlays crisp contour lines on top of the shaded 3D heightfield mesh.",
            quip: "Instant Joy Division album cover / synthwave aesthetic.",
        },
        HelpTopic::CfgGrid => WikiEntry {
            category: "CFG / VIEW",
            title: "3D Floor Reference Grid",
            summary: "Toggles the subtle frequency/time reference grid beneath the 3D heightfield.",
            quip: "Floor grid so your 3D terrain isn't just floating in the void.",
        },
        HelpTopic::CfgGainDown => WikiEntry {
            category: "CFG / VIEW",
            title: "Decrease 3D Height Scale",
            summary: "Flattens vertical elevation of the 3D spectrogram peaks (down to 0.20x).",
            quip: "Chill the 3D peaks down when your master is way too loud.",
        },
        HelpTopic::CfgGainUp => WikiEntry {
            category: "CFG / VIEW",
            title: "Increase 3D Height Scale",
            summary: "Boosts vertical elevation of the 3D spectrogram peaks (up to 1.20x) to exaggerate quiet details.",
            quip: "Crank it up to inspect tiny ghost notes and noise floors.",
        },
        HelpTopic::CfgPause => WikiEntry {
            category: "CFG / VIEW",
            title: "Pause / Resume Display",
            summary: "Freezes all meters, spectrum, and STORY scrolling so you can inspect details or drag-pan the timeline.",
            quip: "ZA WARUDO! Freeze the screen to inspect that sus click.",
        },
        HelpTopic::CfgResetView => WikiEntry {
            category: "CFG / VIEW",
            title: "Reset View & Take",
            summary: "Resets integrated loudness, clears the STORY take, and snaps the 3D camera back to Isometric.",
            quip: "Resets meters, take, and camera when you've orbited into Narnia.",
        },

        // --- 20 Mastering Lint Rules ---
        HelpTopic::LintRule(rule) => rule_wiki(rule),
    }
}

/// Centralized wiki entries for all 20 mastering checkup rules.
pub fn rule_wiki(rule: RuleId) -> WikiEntry {
    match rule {
        RuleId::LoudTarget => WikiEntry {
            category: "LINT / LOUD",
            title: "LOUD.TARGET - Integrated LUFS",
            summary: "Compares integrated program loudness against the active Delivery Profile target and computes streaming normalization shift.",
            quip: "Pushing -5 LUFS? Spotify's fader is about to humble you.",
        },
        RuleId::PeakTrue => WikiEntry {
            category: "LINT / PEAK",
            title: "PEAK.TRUE - True Peak Ceiling",
            summary: "Measures 4x oversampled inter-sample peaks (dBTP) against your delivery ceiling (typically -1.0 or -2.0 dBTP).",
            quip: "0.0 dBFS looked safe until AAC/MP3 turned it into static.",
        },
        RuleId::PeakClip => WikiEntry {
            category: "LINT / PEAK",
            title: "PEAK.CLIP - Flat-Top Clipping",
            summary: "Detects consecutive full-scale digital samples flattened at 0 dBFS.",
            quip: "Soft clipper on the drum bus: cool. Flat-topping the master: bro.",
        },
        RuleId::LoudUpHeadroom => WikiEntry {
            category: "LINT / LOUD",
            title: "LOUD.UPHEADROOM - Upward Norm",
            summary: "Checks whether quiet masters have enough peak headroom if a platform turns them UP toward target LUFS.",
            quip: "Quiet mix + giant stray snare spike = Spotify limiter jumpscare.",
        },
        RuleId::DynPsr => WikiEntry {
            category: "LINT / DYN",
            title: "DYN.PSR - Micro-Dynamics",
            summary: "Checks Peak-to-Short-Term Loudness Ratio in loud passages. Sustained PSR under 6-8 dB sounds hyper-compressed.",
            quip: "Sosig + 3x OTT + Soundgoodizer energy. Give the snare some air!",
        },
        RuleId::DynPlrDr => WikiEntry {
            category: "LINT / DYN",
            title: "DYN.PLR_DR - Program DR Score",
            summary: "Evaluates overall Peak-to-Loudness Ratio and TT-DR dynamic range score for the full take.",
            quip: "Death Magnetic scored DR3. You can do better than Metallica '08.",
        },
        RuleId::DynMacro => WikiEntry {
            category: "LINT / DYN",
            title: "DYN.MACRO - Macro Contrast (LRA)",
            summary: "Measures Loudness Range (LRA) and contrast between quiet verses and peak choruses.",
            quip: "If the verse is -6 LUFS and the chorus is -6 LUFS, where's the drop?",
        },
        RuleId::DynPlateau => WikiEntry {
            category: "LINT / DYN",
            title: "DYN.PLATEAU - Brickwall Share",
            summary: "Flags excessive time spent pinned flat against a brickwall limiter ceiling.",
            quip: "Bro exported a literal rectangle. Check your limiter threshold.",
        },
        RuleId::ToneBalance => WikiEntry {
            category: "LINT / TONE",
            title: "TONE.BALANCE - 6-Band LTAS",
            summary: "Compares long-term average energy across 6 macro bands (SUB to AIR) against your chosen Reference Profile.",
            quip: "Too much 200 Hz mud or zero air - check the EQ Guide in the rail.",
        },
        RuleId::ToneTilt => WikiEntry {
            category: "LINT / TONE",
            title: "TONE.TILT - Spectral Slope",
            summary: "Measures overall spectral tilt (dB/octave from 100 Hz to 10 kHz) to spot overly dark or harsh/bright masters.",
            quip: "Too dark = pillow over speakers. Too bright = 3 kHz ear bleed.",
        },
        RuleId::ToneResonance => WikiEntry {
            category: "LINT / TONE",
            title: "TONE.RESONANCE - Persistent Ring",
            summary: "Hunts narrow 1/3-octave frequency spikes that stick out persistently across the take.",
            quip: "That one whistling frequency your ears stopped hearing 2 hours ago.",
        },
        RuleId::ToneSub => WikiEntry {
            category: "LINT / TONE",
            title: "TONE.SUB - Subsonic Rumble",
            summary: "Detects excessive energy below 30 Hz relative to 30-60 Hz bass - invisible rumble that eats limiter headroom.",
            quip: "18 Hz rumble isn't 'warmth', it's just eating your limiter alive.",
        },
        RuleId::ToneBandlimit => WikiEntry {
            category: "LINT / TONE",
            title: "TONE.BANDLIMIT - Cutoff / Air",
            summary: "Flags steep high-frequency brickwall cutoffs (often from an accidental MP3 stem) or abnormal ultrasonic energy.",
            quip: "Hard shelf at 16 kHz? Be honest, you used a YouTube-to-MP3 acapella.",
        },
        RuleId::StereoMono => WikiEntry {
            category: "LINT / STEREO",
            title: "STEREO.MONO - Mono Fold-Down",
            summary: "Checks full-band phase correlation and loudness loss when L+R collapses to mono.",
            quip: "Sounds huge on headphones, disappears completely on a phone speaker.",
        },
        RuleId::StereoLowEnd => WikiEntry {
            category: "LINT / STEREO",
            title: "STEREO.LOWEND - Bass Mono Check",
            summary: "Verifies phase correlation below 150 Hz so kick and sub stay solid in mono and on vinyl.",
            quip: "Mono your lows below 120 Hz. Wide 808s die in the club.",
        },
        RuleId::StereoBalance => WikiEntry {
            category: "LINT / STEREO",
            title: "STEREO.BALANCE - L/R Tilt",
            summary: "Checks long-term left/right integrated loudness balance for unintended stereo leaning.",
            quip: "Hard-panned guitar without a buddy? Listeners will check their cable.",
        },
        RuleId::IntegDc => WikiEntry {
            category: "LINT / INTEG",
            title: "INTEG.DC - DC Offset",
            summary: "Detects constant non-zero waveform bias that wastes headroom and causes clicks at edit boundaries.",
            quip: "Free headroom hack: slap a 10 Hz high-pass on it and move on.",
        },
        RuleId::IntegBits => WikiEntry {
            category: "LINT / INTEG",
            title: "INTEG.BITS - Bit Depth & Noise",
            summary: "Estimates effective bit depth and quiet-passage noise floor to catch accidental 8/12-bit truncation or hum.",
            quip: "That 'analog warmth' might just be your air conditioner + 12 dB of OTT.",
        },
        RuleId::IntegClick => WikiEntry {
            category: "LINT / INTEG",
            title: "INTEG.CLICK - Digital Clicks",
            summary: "Detects sharp single-sample discontinuities from un-faded edits, buffer dropouts, or bad loop splices.",
            quip: "Forgot a zero-crossing fade on that vocal chop? Check amber WAVE ticks.",
        },
        RuleId::IntegEdges => WikiEntry {
            category: "LINT / INTEG",
            title: "INTEG.EDGES - Dropouts & Edges",
            summary: "Checks for unexpected mid-program digital silence dropouts or abrupt un-faded starts/endings.",
            quip: "Raw un-faded chop at 0:00? Slap a 5 ms fade on it, done.",
        },
    }
}

/// Live status quip for a specific lint rule based on its current [`CheckStatus`].
pub fn rule_status_badge(status: CheckStatus) -> (&'static str, Color) {
    match status {
        CheckStatus::Pass => ("PASS", Color::GREEN),
        CheckStatus::Info => ("INFO", Color::CYAN),
        CheckStatus::Warn => ("WARN", Color::AMBER),
        CheckStatus::Fail => ("FAIL", Color::RED),
    }
}

/// Resolved tooltip ready to paint at the end of a frame.
#[derive(Clone, Debug)]
pub struct HelpTip {
    /// Inspected control or panel rectangle.
    pub anchor: Rect,
    /// Short uppercase category tag.
    pub category: &'static str,
    /// Main title.
    pub title: Cow<'static, str>,
    /// Optional live value or status badge displayed on the right of the header.
    pub badge: Option<Cow<'static, str>>,
    /// Plain-English explanation.
    pub summary: Cow<'static, str>,
    /// Amusing studio quip / actionable hint.
    pub quip: Cow<'static, str>,
    /// Border and header accent color.
    pub accent: Color,
}

/// Per-frame immediate-mode tooltip collector.
///
/// Zero-cost when `enabled == false`. Painter's-order registration means foreground
/// widgets (buttons, scorecard dots, CFG popover) naturally override background panels.
pub struct HelpTracker {
    enabled: bool,
    mouse: Vec2,
    active: Option<HelpTip>,
    avoid_rects: Vec<Rect>,
}

impl HelpTracker {
    /// Look up the primary keyboard shortcut badge for a [`HelpTopic`].
    pub fn topic_shortcut(topic: HelpTopic) -> Option<&'static str> {
        match topic {
            HelpTopic::TabStory => Some("1"),
            HelpTopic::TabSpec => Some("2"),
            HelpTopic::Tab2D => Some("3"),
            HelpTopic::TabBoth => Some("4"),
            HelpTopic::Tab3D => Some("5"),
            HelpTopic::LinkBadge => Some("L / S+L"),
            HelpTopic::KeyToggle => Some("K: LIST"),
            HelpTopic::HelpToggle => Some("F1 / ?"),
            HelpTopic::CfgToggle => Some("C / ,"),
            HelpTopic::CamIso => Some("6"),
            HelpTopic::CamTop => Some("7"),
            HelpTopic::CamFront => Some("8"),
            HelpTopic::CamSide => Some("9"),
            HelpTopic::CamMeshQuality => Some("Q / S+Q"),
            HelpTopic::CamFreqScale => Some("S"),
            HelpTopic::CamPalette => Some("G / S+G"),
            HelpTopic::StoryWin15s => Some("6"),
            HelpTopic::StoryWin30s => Some("7"),
            HelpTopic::StoryWin2m => Some("8"),
            HelpTopic::StoryWinAll => Some("9"),
            HelpTopic::StoryDelivery => Some("D / S+D"),
            HelpTopic::StoryReference => Some("T / S+T"),
            HelpTopic::StoryExportJson => Some("E"),
            HelpTopic::StoryReset => Some("R"),
            HelpTopic::StoryFindingsTab | HelpTopic::StoryNarrativeTab => Some("N"),
            HelpTopic::CfgTabLint | HelpTopic::CfgTabSpec | HelpTopic::CfgTabView => Some("TAB"),
            HelpTopic::CfgDelivery => Some("D / S+D"),
            HelpTopic::CfgReference => Some("T / S+T"),
            HelpTopic::CfgLinkRole => Some("L / S+L"),
            HelpTopic::CfgSlaveMode => Some("U"),
            HelpTopic::CfgMatchStrength => Some("I / S+I"),
            HelpTopic::CfgMeterTarget => Some("Y / S+Y"),
            HelpTopic::CfgExportJson => Some("E"),
            HelpTopic::CfgReset => Some("R"),
            HelpTopic::CfgTransformMode => Some("M / S+M"),
            HelpTopic::CfgAnalysisMode => Some("X / S+X"),
            HelpTopic::CfgFftSize => Some("F / S+F"),
            HelpTopic::CfgWindowKind => Some("W / S+W"),
            HelpTopic::CfgFreqScale => Some("S"),
            HelpTopic::CfgDecayRate => Some("A / S+A"),
            HelpTopic::CfgToneOverlay => Some("O"),
            HelpTopic::CfgPalette => Some("G / S+G"),
            HelpTopic::CfgChartSmooth => Some("H / S+H"),
            HelpTopic::CfgMeshQuality => Some("Q / S+Q"),
            HelpTopic::CfgWireframe => Some("V"),
            HelpTopic::CfgGrid => Some("B"),
            HelpTopic::CfgGainDown => Some("["),
            HelpTopic::CfgGainUp => Some("]"),
            HelpTopic::CfgPause => Some("P"),
            HelpTopic::CfgResetView => Some("S+R"),
            _ => None,
        }
    }

    /// Create a tracker for the current frame.
    #[inline]
    pub fn new(enabled: bool, mouse: Vec2) -> Self {
        Self {
            enabled,
            mouse,
            active: None,
            avoid_rects: Vec::new(),
        }
    }

    /// Whether Help Mode is currently active.
    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Register a rectangle (such as a live crosshair readout) that the tooltip
    /// should try not to overlap so both live in visual harmony.
    #[inline]
    pub fn avoid(&mut self, rect: Rect) {
        if self.enabled {
            self.avoid_rects.push(rect);
        }
    }

    /// Register a standard wiki topic for `rect` using its default summary and quip.
    #[inline]
    pub fn topic(&mut self, rect: Rect, topic: HelpTopic, accent: Color) {
        if !self.enabled || !rect.contains(self.mouse) {
            return;
        }
        let w = wiki(topic);
        self.active = Some(HelpTip {
            anchor: rect,
            category: w.category,
            title: Cow::Borrowed(w.title),
            badge: Self::topic_shortcut(topic).map(Cow::Borrowed),
            summary: Cow::Borrowed(w.summary),
            quip: Cow::Borrowed(w.quip),
            accent,
        });
    }

    /// Register a wiki topic with a live status/value badge and optional live-reactive quip.
    #[inline]
    pub fn topic_live(
        &mut self,
        rect: Rect,
        topic: HelpTopic,
        badge: Option<String>,
        live_quip: Option<String>,
        accent: Color,
    ) {
        if !self.enabled || !rect.contains(self.mouse) {
            return;
        }
        let w = wiki(topic);
        let merged_badge = match (badge, Self::topic_shortcut(topic)) {
            (Some(b), Some(k)) => Some(Cow::Owned(format!("{b} [{k}]"))),
            (Some(b), None) => Some(Cow::Owned(b)),
            (None, Some(k)) => Some(Cow::Borrowed(k)),
            (None, None) => None,
        };
        self.active = Some(HelpTip {
            anchor: rect,
            category: w.category,
            title: Cow::Borrowed(w.title),
            badge: merged_badge,
            summary: Cow::Borrowed(w.summary),
            quip: live_quip.map(Cow::Owned).unwrap_or(Cow::Borrowed(w.quip)),
            accent,
        });
    }

    /// Register a lint rule dot or finding row with its live [`CheckStatus`] and optional custom quip.
    #[inline]
    pub fn rule(
        &mut self,
        rect: Rect,
        rule: RuleId,
        status: CheckStatus,
        extra_detail: Option<String>,
    ) {
        if !self.enabled || !rect.contains(self.mouse) {
            return;
        }
        let w = rule_wiki(rule);
        let (st_lbl, st_col) = rule_status_badge(status);
        let quip = match extra_detail {
            Some(detail) => Cow::Owned(detail),
            None => Cow::Borrowed(w.quip),
        };
        self.active = Some(HelpTip {
            anchor: rect,
            category: w.category,
            title: Cow::Borrowed(w.title),
            badge: Some(Cow::Borrowed(st_lbl)),
            summary: Cow::Borrowed(w.summary),
            quip,
            accent: st_col,
        });
    }

    /// Access the currently matched tip (useful for tests).
    #[inline]
    pub fn active(&self) -> Option<&HelpTip> {
        self.active.as_ref()
    }

    /// Render the active tooltip card (or subtle idle pill) on top of the frame.
    pub fn draw(&self, d: &mut Draw) {
        if !self.enabled {
            return;
        }

        let Some(tip) = &self.active else {
            // Unobtrusive idle pill when cursor is over an unregistered gap.
            let msg = "HELP MODE ON - Hover any panel, lane, meter, or control (? to exit)";
            let pw = (msg.len() as f32 * 6.0 + 14.0).min(d.width - 12.0);
            let pill = Rect::new(8.0, (d.height - 24.0).max(32.0), pw, 18.0);
            d.draw_rectangle_rec(pill, Color::rgba(16, 18, 26, 232));
            d.draw_rectangle_lines(pill, 1.0, Color::CYAN.with_alpha(180));
            d.draw_text(msg, pill.x + 7.0, pill.y + 5.0, 8.0, Color::CYAN);
            return;
        };

        // 1. Crisp, harmonious highlight around the currently hovered panel or control.
        let is_small = tip.anchor.w < 260.0 && tip.anchor.h < 120.0;
        let rim_alpha = if is_small { 235 } else { 185 };
        let fill_alpha = if is_small { 26 } else { 14 };
        d.draw_rectangle_rec(tip.anchor, tip.accent.with_alpha(fill_alpha));
        d.draw_rectangle_lines(tip.anchor, 1.5, tip.accent.with_alpha(rim_alpha));
        // Subtle studio reticle corner ticks on larger panels so the active panel pops cleanly.
        if tip.anchor.w >= 72.0 && tip.anchor.h >= 24.0 {
            let a = tip.anchor;
            let t = 7.0_f32.min(a.w * 0.25).min(a.h * 0.35);
            let c = tip.accent;
            // Top-left
            d.draw_line_ex(Vec2::new(a.x, a.y), Vec2::new(a.x + t, a.y), 2.0, c);
            d.draw_line_ex(Vec2::new(a.x, a.y), Vec2::new(a.x, a.y + t), 2.0, c);
            // Top-right
            d.draw_line_ex(
                Vec2::new(a.x + a.w - t, a.y),
                Vec2::new(a.x + a.w, a.y),
                2.0,
                c,
            );
            d.draw_line_ex(
                Vec2::new(a.x + a.w, a.y),
                Vec2::new(a.x + a.w, a.y + t),
                2.0,
                c,
            );
            // Bottom-left
            d.draw_line_ex(
                Vec2::new(a.x, a.y + a.h),
                Vec2::new(a.x + t, a.y + a.h),
                2.0,
                c,
            );
            d.draw_line_ex(
                Vec2::new(a.x, a.y + a.h - t),
                Vec2::new(a.x, a.y + a.h),
                2.0,
                c,
            );
            // Bottom-right
            d.draw_line_ex(
                Vec2::new(a.x + a.w - t, a.y + a.h),
                Vec2::new(a.x + a.w, a.y + a.h),
                2.0,
                c,
            );
            d.draw_line_ex(
                Vec2::new(a.x + a.w, a.y + a.h - t),
                Vec2::new(a.x + a.w, a.y + a.h),
                2.0,
                c,
            );
        }

        // 2. Measure and wrap card text (6 px/char, 11 px line height).
        let max_cols = 44usize;
        let summary_lines = wrap_text(&tip.summary, max_cols);
        let quip_lines = wrap_text(&tip.quip, max_cols);

        let badge_chars = tip.badge.as_ref().map(|b| b.len() + 3).unwrap_or(0);
        let hdr_chars = tip.title.len() + badge_chars + 2;
        let body_chars = summary_lines
            .iter()
            .chain(quip_lines.iter())
            .map(|l| l.len())
            .max()
            .unwrap_or(20);
        let cat_chars = tip.category.len() + 2;
        let content_cols = hdr_chars
            .max(body_chars)
            .max(cat_chars)
            .clamp(24, max_cols + 4);

        let pad_x = 9.0;
        let line_h = 11.0;
        let hdr_h = 24.0; // category micro-label + title row
        let body_h = (summary_lines.len() as f32) * line_h;
        let quip_h = (quip_lines.len() as f32) * line_h;
        let card_w = (content_cols as f32 * 6.0 + pad_x * 2.0).min(d.width - 12.0);
        let card_h = hdr_h + 6.0 + body_h + 7.0 + quip_h + 8.0;

        // 3. Smart harmonious placement: avoid viewport edges, crosshair boxes, and small anchors.
        let card = place_card(
            self.mouse,
            tip.anchor,
            card_w,
            card_h,
            d.width,
            d.height,
            &self.avoid_rects,
        );

        // 4. Paint card: soft shadow, dark slate body, accent header strip, crisp border.
        let shadow = Rect::new(card.x + 3.0, card.y + 3.0, card.w, card.h);
        d.draw_rectangle_rec(shadow, Color::rgba(0, 0, 0, 125));
        d.draw_rectangle_rec(card, Color::rgba(15, 17, 24, 246));

        let hdr_rect = Rect::new(card.x + 1.0, card.y + 1.0, (card.w - 2.0).max(0.0), hdr_h);
        d.draw_rectangle_rec(hdr_rect, tip.accent.with_alpha(34));
        d.draw_line_ex(
            Vec2::new(card.x + 1.0, card.y + hdr_h + 1.0),
            Vec2::new(card.x + card.w - 1.0, card.y + hdr_h + 1.0),
            1.0,
            tip.accent.with_alpha(95),
        );
        d.draw_rectangle_lines(card, 1.0, tip.accent.with_alpha(220));

        // Category micro-tag + Title + optional live badge
        d.draw_text(tip.category, card.x + pad_x, card.y + 4.0, 8.0, tip.accent);
        if let Some(badge) = &tip.badge {
            let bw = badge.len() as f32 * 6.0 + 8.0;
            let bx = card.x + card.w - pad_x - bw;
            let br = Rect::new(bx, card.y + 3.0, bw, 11.0);
            d.draw_rectangle_rec(br, tip.accent.with_alpha(48));
            d.draw_rectangle_lines(br, 1.0, tip.accent.with_alpha(180));
            d.draw_text(badge, bx + 4.0, card.y + 5.0, 8.0, Color::WHITE);
        }
        d.draw_text(&tip.title, card.x + pad_x, card.y + 14.0, 8.0, Color::WHITE);

        // Summary body
        let mut ty = card.y + hdr_h + 6.0;
        for line in &summary_lines {
            d.draw_text(line, card.x + pad_x, ty, 8.0, Color::TEXT);
            ty += line_h;
        }

        // Hairline divider + amusing studio quip
        ty += 2.0;
        d.draw_line_ex(
            Vec2::new(card.x + pad_x, ty),
            Vec2::new(card.x + card.w - pad_x, ty),
            1.0,
            Color::rgb(36, 40, 52),
        );
        ty += 5.0;
        for line in &quip_lines {
            d.draw_text(line, card.x + pad_x, ty, 8.0, Color::AMBER);
            ty += line_h;
        }
    }
}

/// Word-wrap `text` into lines of at most `max_cols` characters.
pub fn wrap_text(text: &str, max_cols: usize) -> Vec<String> {
    let max_cols = max_cols.max(8);
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if cur.is_empty() {
            if word.len() <= max_cols {
                cur.push_str(word);
            } else {
                // Hard-break an extra-long token safely on char boundaries.
                let mut chunk = String::new();
                for ch in word.chars() {
                    if chunk.len() >= max_cols {
                        lines.push(std::mem::take(&mut chunk));
                    }
                    chunk.push(ch);
                }
                cur = chunk;
            }
        } else if cur.len() + 1 + word.len() <= max_cols {
            cur.push(' ');
            cur.push_str(word);
        } else {
            lines.push(std::mem::take(&mut cur));
            cur.push_str(word);
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn overlap_area(a: Rect, b: Rect) -> f32 {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    (x1 - x0).max(0.0) * (y1 - y0).max(0.0)
}

/// Place a tooltip card harmoniously inside `(0..vw, 0..vh)`, avoiding `avoid_rects`
/// and small hovered controls while staying visually close to the cursor.
pub fn place_card(
    mouse: Vec2,
    anchor: Rect,
    card_w: f32,
    card_h: f32,
    vw: f32,
    vh: f32,
    avoid_rects: &[Rect],
) -> Rect {
    let margin = 6.0;
    let clamp_rect = |x: f32, y: f32| -> Rect {
        let cx = x.clamp(margin, (vw - card_w - margin).max(margin));
        let cy = y.clamp(margin, (vh - card_h - margin).max(margin));
        Rect::new(cx, cy, card_w, card_h)
    };

    let is_top_bar = anchor.y < 30.0 && anchor.h <= 26.0;
    let is_small = anchor.w < 260.0 && anchor.h < 90.0;

    let candidates: [Rect; 6] = if is_top_bar {
        // Anchor cleanly beneath top-bar controls so the bar and ? button stay visible.
        [
            clamp_rect(anchor.x, anchor.y + anchor.h + 8.0),
            clamp_rect(anchor.x + anchor.w - card_w, anchor.y + anchor.h + 8.0),
            clamp_rect(mouse.x + 14.0, anchor.y + anchor.h + 8.0),
            clamp_rect(mouse.x - card_w - 14.0, anchor.y + anchor.h + 8.0),
            clamp_rect(mouse.x + 14.0, mouse.y + 18.0),
            clamp_rect(mouse.x - card_w - 14.0, mouse.y + 18.0),
        ]
    } else {
        // Prefer below-right (away from above-right crosshairs), then flip cleanly.
        [
            clamp_rect(mouse.x + 16.0, mouse.y + 20.0),
            clamp_rect(mouse.x - card_w - 16.0, mouse.y + 20.0),
            clamp_rect(mouse.x + 16.0, mouse.y - card_h - 16.0),
            clamp_rect(mouse.x - card_w - 16.0, mouse.y - card_h - 16.0),
            clamp_rect(anchor.x - card_w - 10.0, anchor.y),
            clamp_rect(anchor.x + anchor.w + 10.0, anchor.y),
        ]
    };

    let mut best = candidates[0];
    let mut best_cost = f32::INFINITY;

    for (idx, cand) in candidates.iter().enumerate() {
        let mut cost = idx as f32 * 40.0; // slight preference for natural reading order
        for av in avoid_rects {
            cost += overlap_area(*cand, *av) * 20.0;
        }
        if is_small {
            cost += overlap_area(*cand, anchor) * 8.0;
        }
        // Avoid sitting directly under the cursor tip.
        let cursor_box = Rect::new(mouse.x - 4.0, mouse.y - 4.0, 8.0, 8.0);
        cost += overlap_area(*cand, cursor_box) * 40.0;

        if cost < best_cost {
            best_cost = cost;
            best = *cand;
        }
    }

    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_text_respects_width() {
        let lines = wrap_text(
            "Zero-latency passthrough audio analyzer with a 20-rule mastering linter.",
            24,
        );
        assert!(lines.len() >= 3);
        for l in &lines {
            assert!(l.len() <= 24, "line too long: '{l}' ({})", l.len());
        }
    }

    #[test]
    fn place_card_stays_within_viewport_all_corners() {
        let corners = [
            Vec2::new(2.0, 2.0),
            Vec2::new(958.0, 2.0),
            Vec2::new(2.0, 558.0),
            Vec2::new(958.0, 558.0),
        ];
        for m in corners {
            let r = place_card(
                m,
                Rect::new(m.x, m.y, 20.0, 18.0),
                260.0,
                96.0,
                960.0,
                560.0,
                &[],
            );
            assert!(
                r.x >= 6.0 && r.x + r.w <= 954.0 + 0.01,
                "x out of bounds: {r:?}"
            );
            assert!(
                r.y >= 6.0 && r.y + r.h <= 554.0 + 0.01,
                "y out of bounds: {r:?}"
            );
        }
    }

    #[test]
    fn place_card_avoids_crosshair_rect() {
        let mouse = Vec2::new(300.0, 200.0);
        let crosshair = Rect::new(310.0, 210.0, 160.0, 20.0);
        let r = place_card(
            mouse,
            Rect::new(0.0, 27.0, 700.0, 500.0),
            240.0,
            90.0,
            960.0,
            560.0,
            &[crosshair],
        );
        assert_eq!(
            overlap_area(r, crosshair),
            0.0,
            "tooltip overlapped crosshair: {r:?}"
        );
    }

    #[test]
    fn tracker_noop_when_disabled_and_painters_order_overrides() {
        let mut off = HelpTracker::new(false, Vec2::new(15.0, 15.0));
        off.topic(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            HelpTopic::SpecPlot,
            Color::CYAN,
        );
        assert!(off.active().is_none());

        let mut on = HelpTracker::new(true, Vec2::new(15.0, 15.0));
        on.topic(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            HelpTopic::SpecPlot,
            Color::CYAN,
        );
        on.topic(
            Rect::new(10.0, 10.0, 20.0, 20.0),
            HelpTopic::HelpToggle,
            Color::AMBER,
        );
        let tip = on.active().expect("expected active tip");
        assert_eq!(tip.category, "HELP MODE");
    }

    #[test]
    fn all_20_rules_have_printable_ascii_wiki_entries() {
        for rule in RuleId::ALL {
            let entry = rule_wiki(rule);
            assert!(!entry.title.is_empty());
            assert!(!entry.summary.is_empty());
            assert!(!entry.quip.is_empty());
            for s in [entry.category, entry.title, entry.summary, entry.quip] {
                assert!(
                    s.chars()
                        .all(|c| c.is_ascii() && (0x20..=0x7E).contains(&(c as u8))),
                    "non-printable ASCII in rule {:?}: {s:?}",
                    rule
                );
            }
        }
    }
}
