// SPDX-License-Identifier: AGPL-3.0-or-later

//! User settings: `settings.json` in the data folder (PLAN.md §3.6), human
//! editable. Unknown keys are ignored and missing ones take their defaults, so
//! old and hand-edited files keep working. The app reads the file before the
//! first frame (the theme is needed to draw it) and writes it off the UI thread.

use kitab_theme::{Accent, CodeTheme, Density};
use serde::{Deserialize, Serialize};

/// The settings format version, independent of the app version (PLAN.md §11).
pub const SETTINGS_VERSION: u32 = 1;

/// The interface sizes on offer (Settings › Appearance), in percent.
pub const UI_SCALES: [u16; 7] = [90, 100, 110, 125, 150, 175, 200];

/// Interface size works only where Kitab's gpui patch scales windows
/// (Windows). Elsewhere the setting is hidden: it would do nothing.
pub const UI_SCALE_WORKS: bool = cfg!(windows);

/// Markdown text sizes on offer (Settings › Reading), in percent. A
/// Markdown file opens at this size; zoom changes it per file from there.
pub const MD_TEXT_SIZES: [u16; 7] = [100, 125, 150, 175, 200, 250, 300];

/// How a PDF, comic or XPS file is sized the first time it is opened
/// (Settings › Reading). A document opened before comes back as it was left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OpenZoom {
    /// The page as wide as the window.
    #[default]
    FitWidth,
    /// The whole page in the window.
    FitPage,
    /// 100 %.
    ActualSize,
}

impl OpenZoom {
    pub const ALL: [OpenZoom; 3] = [Self::FitWidth, Self::FitPage, Self::ActualSize];

    pub fn label(self) -> &'static str {
        match self {
            Self::FitWidth => "Fit width",
            Self::FitPage => "Fit page",
            Self::ActualSize => "Actual size",
        }
    }

    pub fn mode(self) -> kitab_core::ZoomMode {
        match self {
            Self::FitWidth => kitab_core::ZoomMode::FitWidth,
            Self::FitPage => kitab_core::ZoomMode::FitPage,
            Self::ActualSize => kitab_core::ZoomMode::ActualSize,
        }
    }
}

/// Pages across for a document opened for the first time (Settings ›
/// Reading, GitHub #68). A document opened before keeps its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OpenSpread {
    #[default]
    Single,
    Two,
    Book,
}

impl OpenSpread {
    pub const ALL: [OpenSpread; 3] = [Self::Single, Self::Two, Self::Book];

    pub fn label(self) -> &'static str {
        match self {
            Self::Single => "Single page",
            Self::Two => "Two pages",
            Self::Book => "Book view",
        }
    }

    pub fn spread(self) -> kitab_core::Spread {
        match self {
            Self::Single => kitab_core::Spread::Single,
            Self::Two => kitab_core::Spread::Two,
            Self::Book => kitab_core::Spread::Book,
        }
    }
}

/// Which documents a click on the page's left or right third turns the
/// page in, and a click in its middle shows or hides everything around the
/// page (Settings › Reading, GitHub #72). Off by default: a click there
/// otherwise starts a text selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PageZones {
    #[default]
    Off,
    Comics,
    All,
}

impl PageZones {
    pub const ALL: [PageZones; 3] = [Self::Off, Self::Comics, Self::All];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Comics => "Comics",
            Self::All => "All documents",
        }
    }
}

/// The typeface Markdown is read in (the dock's Aa button, Settings › Reading).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MdFace {
    /// The system's interface font (Segoe UI, San Francisco, …).
    #[default]
    System,
    Serif,
    Mono,
}

impl MdFace {
    pub const ALL: [MdFace; 3] = [Self::System, Self::Serif, Self::Mono];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Serif => "Serif",
            Self::Mono => "Mono",
        }
    }

    /// The next one, for the dock's button.
    pub fn next(self) -> Self {
        match self {
            Self::System => Self::Serif,
            Self::Serif => Self::Mono,
            Self::Mono => Self::System,
        }
    }

    /// The font family to set.
    pub fn family(self) -> &'static str {
        match self {
            Self::System => {
                if cfg!(target_os = "macos") {
                    ".SystemUIFont"
                } else if cfg!(windows) {
                    "Segoe UI"
                } else {
                    "Noto Sans"
                }
            }
            // Cambria on Windows: lining figures (Georgia's old-style "1"
            // reads as "ı").
            Self::Serif => {
                if cfg!(windows) {
                    "Cambria"
                } else {
                    "Georgia"
                }
            }
            Self::Mono => {
                if cfg!(target_os = "macos") {
                    "Menlo"
                } else if cfg!(windows) {
                    "Consolas"
                } else {
                    "DejaVu Sans Mono"
                }
            }
        }
    }
}

/// What Kitab shows when it starts without a file (Settings › General).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Startup {
    /// The tabs open when Kitab last closed (files it was started with join them).
    #[default]
    Restore,
    /// Home, with no tabs.
    Home,
    /// Only the tab that was showing when Kitab last closed.
    LastFile,
}

impl Startup {
    pub const ALL: [Startup; 3] = [Self::Restore, Self::LastFile, Self::Home];
    pub fn label(self) -> &'static str {
        match self {
            Self::Restore => "The tabs I had open",
            Self::LastFile => "The last file I read",
            Self::Home => "Home",
        }
    }
}

impl PageColour {
    pub const ALL: [PageColour; 5] = [
        Self::Original,
        Self::Grey,
        Self::Dark,
        Self::Theme,
        Self::Custom,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Original => "As the file has them",
            Self::Grey => "Soft grey",
            Self::Dark => "Dark",
            Self::Theme => "Theme colours",
            Self::Custom => "Custom",
        }
    }
}

/// How the pages of PDFs, comics, DjVu and XPS are coloured (Settings ›
/// Reading). Books, Markdown and text follow the theme already.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PageColour {
    /// As the file draws them.
    #[default]
    Original,
    /// White paper softened to a light grey, ink kept (less glare).
    Grey,
    /// Light and dark swapped, colours kept (night reading).
    Dark,
    /// White paper takes the theme's page colour, black ink its text colour.
    Theme,
    /// White paper takes a colour of one's own (`page_colour_custom`).
    Custom,
}

/// Page colour › Custom until another is picked.
pub const PAGE_COLOUR_CUSTOM: &str = kitab_theme::paper::DEFAULT;

/// The gap between comic pages unless changed, the same as other documents'.
pub const COMIC_GAP_DEFAULT: u16 = 22;
/// The widest gap the Comics setting offers.
pub const COMIC_GAP_MAX: u16 = 40;
/// The space around a book's pages (EPUB, MOBI, FB2...), the same as other
/// documents' unless changed (GitHub #71).
pub const BOOK_EDGE_DEFAULT: u16 = 22;
/// Two pages side by side meet at the spine unless changed (GitHub #26).
pub const SPREAD_GAP_DEFAULT: u16 = 0;

/// How far a notch of the mouse wheel scrolls the pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WheelStep {
    Shorter,
    Short,
    #[default]
    Normal,
    Long,
}

impl WheelStep {
    pub const ALL: [WheelStep; 4] = [Self::Shorter, Self::Short, Self::Normal, Self::Long];
    pub fn label(self) -> &'static str {
        match self {
            Self::Shorter => "Shorter",
            Self::Short => "Short",
            Self::Normal => "Normal",
            Self::Long => "Long",
        }
    }
    /// Pixels a line of the wheel scrolls (a notch is usually three lines).
    /// Normal is about 100 px a notch, as a web browser scrolls.
    pub fn line_px(self) -> f32 {
        match self {
            Self::Shorter => 16.0,
            Self::Short => 24.0,
            Self::Normal => 33.0,
            Self::Long => 50.0,
        }
    }
}

/// What the tab bar's + does (Settings › Appearance › Tabs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NewTab {
    /// Show Home, with Open file… and the recent books.
    #[default]
    Home,
    /// Go straight to the Open dialog.
    OpenFile,
}

/// Where messages ("Saved", "Couldn't print") appear (Settings › Appearance).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToastAt {
    TopLeft,
    #[default]
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl ToastAt {
    pub const ALL: [ToastAt; 6] = [
        Self::TopLeft,
        Self::TopCenter,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomCenter,
        Self::BottomRight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::TopLeft => "Top left",
            Self::TopCenter => "Top centre",
            Self::TopRight => "Top right",
            Self::BottomLeft => "Bottom left",
            Self::BottomCenter => "Bottom centre",
            Self::BottomRight => "Bottom right",
        }
    }

    pub fn top(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopCenter | Self::TopRight)
    }

    /// 0 left, 1 centre, 2 right.
    pub fn side(self) -> u8 {
        match self {
            Self::TopLeft | Self::BottomLeft => 0,
            Self::TopCenter | Self::BottomCenter => 1,
            Self::TopRight | Self::BottomRight => 2,
        }
    }

    /// The one at `top` (or the bottom) and `side` (0 left, 1 centre, 2 right).
    pub fn at(top: bool, side: u8) -> Self {
        match (top, side) {
            (true, 0) => Self::TopLeft,
            (true, 2) => Self::TopRight,
            (true, _) => Self::TopCenter,
            (false, 0) => Self::BottomLeft,
            (false, 2) => Self::BottomRight,
            (false, _) => Self::BottomCenter,
        }
    }
}

/// How Home shows the books (Settings › Home).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HomeLayout {
    /// A grid of covers.
    #[default]
    Covers,
    /// One book per row: a small cover, the title and author, progress.
    List,
}

impl HomeLayout {
    pub const ALL: [HomeLayout; 2] = [Self::Covers, Self::List];

    pub fn label(self) -> &'static str {
        match self {
            Self::Covers => "Covers",
            Self::List => "List",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Covers => "A shelf of first pages",
            Self::List => "More books on screen, with details",
        }
    }
}

/// How big the covers are on Home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CoverSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl CoverSize {
    pub const ALL: [CoverSize; 3] = [Self::Small, Self::Medium, Self::Large];

    pub fn label(self) -> &'static str {
        match self {
            Self::Small => "Small",
            Self::Medium => "Medium",
            Self::Large => "Large",
        }
    }

    /// A card's width in points.
    pub fn width(self) -> f32 {
        match self {
            Self::Small => 104.0,
            Self::Medium => 132.0,
            Self::Large => 168.0,
        }
    }
}

/// How the reader shows and changes the current page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PageNav {
    /// Floating pill: page field, a track you can click or drag, the total.
    #[default]
    Scrubber,
    /// Floating pill: previous, page field, "of N", next.
    Stepper,
    /// A small page field and total in the bottom-right corner.
    Counter,
    /// Nothing on screen; Ctrl+G still opens the page field.
    Hidden,
}

impl PageNav {
    pub const ALL: [PageNav; 4] = [Self::Scrubber, Self::Stepper, Self::Counter, Self::Hidden];

    pub fn label(self) -> &'static str {
        match self {
            Self::Scrubber => "Scrubber",
            Self::Stepper => "Stepper",
            Self::Counter => "Counter",
            Self::Hidden => "Hidden",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Scrubber => "Drag or click the track",
            Self::Stepper => "Previous and next buttons",
            Self::Counter => "Quiet, in the corner",
            Self::Hidden => "Ctrl+G when you need it",
        }
    }
}

/// Where the quick dock (zoom, fit, find, rotate, ⋯) floats over the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DockAt {
    Top,
    /// With the page navigator, as one bar.
    #[default]
    Bottom,
    Left,
    Right,
}

/// What the quick dock does after a short pause without pointer movement or
/// keys (Settings › Appearance › Quick dock). It comes back on the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DockIdle {
    #[default]
    Stay,
    /// Turns see-through, still there to click.
    Fade,
    /// Goes away completely.
    Hide,
}

impl DockIdle {
    pub const ALL: [DockIdle; 3] = [Self::Stay, Self::Fade, Self::Hide];

    pub fn label(self) -> &'static str {
        match self {
            Self::Stay => "Stay",
            Self::Fade => "Fade",
            Self::Hide => "Hide",
        }
    }
}

impl DockAt {
    pub const ALL: [DockAt; 4] = [Self::Top, Self::Bottom, Self::Left, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::Bottom => "Bottom",
            Self::Left => "Left",
            Self::Right => "Right",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Top => "Under the tabs",
            Self::Bottom => "With the page navigator",
            Self::Left => "Upright, on the left",
            Self::Right => "Upright, on the right",
        }
    }

    pub fn upright(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

/// Where open documents are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TabsAt {
    /// Along the top, like a browser.
    #[default]
    Top,
    /// A list at the top of the sidebar; no title bar.
    Sidebar,
}

impl TabsAt {
    pub const ALL: [TabsAt; 2] = [Self::Top, Self::Sidebar];

    pub fn label(self) -> &'static str {
        match self {
            Self::Top => "Along the top",
            Self::Sidebar => "In the sidebar",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Top => "Like a browser",
            Self::Sidebar => "Full titles, more page height",
        }
    }
}

/// What minimal mode (F11) hides. The window buttons and a way back stay
/// reachable at the top edge whatever is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MinimalHides {
    pub tabs: bool,
    pub sidebar: bool,
    pub dock: bool,
    pub page_navigator: bool,
    /// The window goes full screen, over the taskbar (GitHub #46).
    pub full_screen: bool,
    /// The corner buttons (sidebar, Exit focus mode) stay out of sight
    /// (GitHub #66). F11, Ctrl+B and the top edge still work.
    pub corner: bool,
}

impl Default for MinimalHides {
    fn default() -> Self {
        Self {
            tabs: true,
            sidebar: true,
            dock: true,
            page_navigator: true,
            full_screen: true,
            corner: false,
        }
    }
}

/// What the quick dock shows (Settings › Appearance › Dock items). More (⋯)
/// and the hide chevron are always there: everything else is reachable from
/// More, and the chevron is how a hidden dock comes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DockItems {
    pub sidebar: bool,
    pub history: bool,
    pub zoom: bool,
    pub fit: bool,
    pub find: bool,
    pub markup: bool,
    pub rotate: bool,
    pub bookmark: bool,
    /// Read aloud: start, pause and resume (stop sits beside it while reading).
    pub read_aloud: bool,
    pub minimal: bool,
    pub print: bool,
    pub password: bool,
}

impl Default for DockItems {
    fn default() -> Self {
        Self {
            sidebar: true,
            history: true,
            zoom: true,
            fit: true,
            find: true,
            markup: true,
            rotate: true,
            bookmark: false,
            read_aloud: true,
            minimal: false,
            print: false,
            password: false,
        }
    }
}

/// Read aloud's voice, speed and tone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadAloud {
    /// A system voice's id; empty for the system's default voice.
    pub voice: String,
    /// Its name, to show before the system's voices are loaded.
    pub voice_name: String,
    /// Speed, a multiple of the voice's own (0.5 to 3).
    pub rate: f32,
    /// Tone, a multiple of the voice's own (0.5 to 1.5).
    pub pitch: f32,
    /// Keep the spoken word in view (scrolling away turns it off for that reading).
    pub follow: bool,
}

impl Default for ReadAloud {
    fn default() -> Self {
        Self {
            voice: String::new(),
            voice_name: String::new(),
            rate: 1.0,
            pitch: 1.0,
            follow: true,
        }
    }
}

impl ReadAloud {
    pub const SPEEDS: [f32; 6] = [0.75, 1.0, 1.25, 1.5, 2.0, 3.0];
    pub const TONES: [(&'static str, f32); 3] = [("Lower", 0.8), ("Normal", 1.0), ("Higher", 1.2)];

    pub fn params(&self) -> kitab_speech::Params {
        kitab_speech::Params {
            rate: self.rate,
            pitch: self.pitch,
        }
        .clamped()
    }

    /// A hand-edited value out of range, pulled back in.
    pub fn clamped(self) -> Self {
        let p = self.params();
        Self {
            voice: self.voice.chars().take(512).collect(),
            voice_name: self.voice_name.chars().take(200).collect(),
            rate: p.rate,
            pitch: p.pitch,
            follow: self.follow,
        }
    }

    /// The voice to ask for: `None` for the system's default.
    pub fn voice(&self) -> Option<String> {
        (!self.voice.is_empty()).then(|| self.voice.clone())
    }
}

/// The buttons that sit in the title bar instead of the dock (Settings ›
/// Appearance › Toolbar). A button here is left out of the dock. More (⋯)
/// lives in one of the two; the dock's hide chevron always stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TitleItems {
    pub sidebar: bool,
    pub history: bool,
    pub zoom: bool,
    pub fit: bool,
    pub find: bool,
    pub markup: bool,
    pub rotate: bool,
    pub bookmark: bool,
    pub minimal: bool,
    pub print: bool,
    pub password: bool,
    /// Read aloud: opens its panel (GitHub #24). Stop joins it while reading.
    pub read_aloud: bool,
    pub more: bool,
    /// Open file… (the title bar only; on Home too).
    pub open: bool,
}

impl TitleItems {
    pub const NONE: TitleItems = TitleItems {
        sidebar: false,
        history: false,
        zoom: false,
        fit: false,
        find: false,
        markup: false,
        rotate: false,
        bookmark: false,
        minimal: false,
        print: false,
        password: false,
        read_aloud: false,
        more: false,
        open: false,
    };
}

impl Default for TitleItems {
    /// Find, Draw, Password and More up top: the dock keeps paging and zoom.
    fn default() -> Self {
        Self {
            find: true,
            markup: true,
            password: true,
            more: true,
            open: true,
            ..Self::NONE
        }
    }
}

/// What the status bar shows (Settings › Reading › Status bar): facts about
/// the file on the left, where you are on the right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusItems {
    pub format: bool,
    pub size: bool,
    /// Pages, or lines in Markdown.
    pub pages: bool,
    /// Words in Markdown.
    pub words: bool,
    /// Minutes to read a Markdown file (at 230 words a minute).
    pub reading_time: bool,
    /// The current page's paper size, or a book's text size.
    pub paper: bool,
    /// "Page 3 of 40", or how far through a Markdown file.
    pub position: bool,
    pub zoom: bool,
    /// Where the file is: its folder and name (your home folder as ~).
    pub path: bool,
}

impl Default for StatusItems {
    fn default() -> Self {
        Self {
            format: true,
            size: true,
            pages: true,
            words: true,
            reading_time: false,
            paper: true,
            position: true,
            zoom: false,
            path: false,
        }
    }
}

/// A whole-look preset (Settings › Appearance › Layout). Not stored: the
/// current settings either match a preset or are "Custom".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// Everything on: motion, depth, the full dock and the scrubber.
    Full,
    /// Lean and fast: no motion, flat surfaces, a small dock, the page counter.
    Minimal,
    Custom,
}

impl Layout {
    pub fn label(self) -> &'static str {
        match self {
            Self::Full => "Full",
            Self::Minimal => "Minimal",
            Self::Custom => "Custom",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Full => "Everything, with motion and depth",
            Self::Minimal => "Fewer controls, no motion, faster",
            Self::Custom => "Your own mix",
        }
    }
}

/// The corner radius of page sheets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PageCorners {
    /// DESIGN.md's 2 px sheet: reads as paper.
    #[default]
    Square,
    Soft,
    Round,
}

impl PageCorners {
    pub const ALL: [PageCorners; 3] = [Self::Square, Self::Soft, Self::Round];

    /// Radius in logical pixels at 100 % zoom; the reader scales it with the page.
    pub fn radius(self) -> f32 {
        match self {
            Self::Square => 2.0,
            Self::Soft => 8.0,
            Self::Round => 16.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Square => "Square",
            Self::Soft => "Soft",
            Self::Round => "Round",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum DensityName {
    Dense,
    #[default]
    Compact,
    Standard,
}

impl From<DensityName> for Density {
    fn from(d: DensityName) -> Self {
        match d {
            DensityName::Dense => Density::Dense,
            DensityName::Compact => Density::Compact,
            DensityName::Standard => Density::Standard,
        }
    }
}

impl From<Density> for DensityName {
    fn from(d: Density) -> Self {
        match d {
            Density::Dense => DensityName::Dense,
            Density::Compact => DensityName::Compact,
            Density::Standard => DensityName::Standard,
        }
    }
}

/// Where the main window was when Kitab last closed: its normal (restored)
/// position and size in screen points, and whether it was maximised.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowPlace {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub maximized: bool,
    /// Windows: the normal rectangle in Windows' own pixels, which puts the
    /// window back exactly on any monitor whatever its scaling.
    pub raw: Option<[i32; 4]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// A built-in theme id (`kitab_theme::BUILTIN_IDS`) or a user theme's
    /// (`user:` and its file name, crate::themes).
    pub theme: String,
    pub density: Density,
    /// A preset or a custom colour; adjusted per theme for contrast.
    pub accent: Accent,
    pub page_nav: PageNav,
    pub page_corners: PageCorners,
    /// Opening and closing motion for menus, dialogs, panels and lists.
    pub animations: bool,
    pub dock: DockAt,
    /// The dock fades or hides while reading; it comes back on pointer movement.
    pub dock_idle: DockIdle,
    pub tabs: TabsAt,
    pub minimal: MinimalHides,
    /// The sidebar (contents, and tabs when they live there) was open last time.
    pub sidebar: bool,
    /// Flat surfaces: shadows reduced to hairline rings (less to draw).
    pub flat: bool,
    /// The dock keeps only zoom, find and ⋯.
    pub dock_compact: bool,
    /// Colours of code blocks in Markdown.
    pub code_theme: CodeTheme,
    /// Text size of books (EPUB, MOBI, FB2, TXT) in points; zoom in a book
    /// changes it.
    pub book_text: f32,
    /// Typeface, line spacing and margins for flowing books (the default
    /// keeps the book's own).
    pub book_style: kitab_core::BookStyle,
    /// The font last picked for books (Settings › Reading › Books › Other
    /// font), kept when a preset is picked again. In use when
    /// `book_style.face` is `Other`.
    pub book_font: String,
    /// Drawing and markup tools (the dock's pen, Ctrl+Shift+D).
    pub markup: bool,
    /// The file info chip at the bottom left (format, size, pages, paper).
    pub file_info: bool,
    /// The dock is tucked into a handle at its edge (Ctrl+.).
    pub dock_hidden: bool,
    /// The file info chip is folded to an "i" button (Ctrl+I).
    pub file_info_folded: bool,
    /// The title bar's and the dock's buttons, in order (GitHub #25).
    pub toolbar: crate::toolbar::Toolbar,
    /// The Toolbar settings' tip (drag to move, + to add) was put away.
    pub toolbar_tip_seen: bool,
    /// Kitab's tools in the file manager's right-click menu (Settings ›
    /// File types). None: as Kitab sees fit (on, but off for a portable copy).
    pub context_menu: Option<bool>,
    /// The status bar's items.
    pub status_items: StatusItems,
    /// Ask GitHub for a newer release shortly after start-up and every six
    /// hours (Settings › About › Check on start-up). On by default, the
    /// owner's call (AGENTS.md rule 12); the switch turns it off.
    pub update_check: bool,
    /// Download a newer release in the background and install it when Kitab
    /// quits (Settings › About › Install updates automatically). On by
    /// default. Only where Kitab installs updates itself (`install::supported`):
    /// the Windows installer and portable zip, macOS and the AppImage; the
    /// Microsoft Store and Flatpak bring their own.
    pub auto_update: bool,
    /// A release the user put off with Later; its pill stays hidden.
    pub skipped_update: String,
    /// The release Install updates automatically last tried to install. Still
    /// offered on a later start, it didn't go in (Windows' permission prompt
    /// refused, the install failed): then it isn't tried by itself again, so
    /// it doesn't ask at every quit. Install or Check now still try.
    pub auto_update_tried: String,
    /// The scroll bar along the right of the pages (Settings › Reading).
    pub scroll_bar: bool,
    /// The scroll bar shows only while the pages move (or the pointer is on
    /// it), and fades out once they stop (GitHub #22).
    pub scroll_bar_fade: bool,
    /// The mouse wheel and the keys glide to where they scroll, instead of
    /// jumping there (Settings › Reading).
    pub smooth_scroll: bool,
    /// Smooth scrolling steps 60 times a second instead of at every display
    /// refresh (120–165 Hz screens): about a third of the CPU, a little less
    /// smooth. Off by default.
    pub scroll_60hz: bool,
    /// How many tabs are open, as a small number in the title bar.
    pub tab_count: bool,
    /// Arrows either side of the tab strip once it overflows, that page
    /// the hidden tabs into view (Settings › Appearance › Tabs). On by
    /// default.
    pub tab_arrows: bool,
    /// The most tabs open at once: one more closes the tab used longest ago.
    /// Off (`None`) by default.
    pub tab_limit: Option<u16>,
    /// The most tabs that come back at the next start. Off by default.
    pub tab_memory: Option<u16>,
    /// File, Edit, View, Go, Tools and Help under the title bar
    /// (Settings › Appearance). Off unless asked for.
    pub menu_bar: bool,
    /// With `menu_bar`: the menus behind a button at the title bar's left
    /// instead of in a row of their own.
    pub menu_button: bool,
    /// How the files Kitab opens look in the file manager (Settings › File
    /// types). Classic unless changed.
    pub doc_icons: kitab_os::assoc::IconStyle,
    /// Read aloud's voice, speed and tone (Settings › Reading).
    pub read_aloud: ReadAloud,
    /// Home: covers or a list, the covers' size, and what's above them.
    pub home_layout: HomeLayout,
    pub cover_size: CoverSize,
    pub home_stats: bool,
    pub home_continue: bool,
    /// The reading progress bar under each book on Home (covers and list).
    pub home_progress: bool,
    /// Cards on Home show the file name instead of the document's title
    /// (GitHub #39).
    pub home_file_names: bool,
    /// Each shelf's order (GitHub #39): a `ShelfKind::sort_key` to a
    /// `ShelfSort::id`. Shelves not in it are most recently opened first.
    pub shelf_sort: std::collections::BTreeMap<String, String>,
    /// Interface size, in percent of the system's scaling (100 = as is).
    pub ui_scale: u16,
    /// Where messages appear.
    pub toast_at: ToastAt,
    /// Markdown's typeface.
    pub md_face: MdFace,
    /// A font of the user's own for Markdown (Settings › Reading ›
    /// Markdown typeface › Other font). Kept when a preset is picked again,
    /// so the dock's Aa button can come back to it.
    pub md_font: String,
    /// Markdown is read in `md_font` instead of `md_face`.
    pub md_custom: bool,
    /// Settings › Reading › Private reading: nothing read is remembered
    /// (`library::Private`), and start-up shows Home. Off until turned on.
    pub private: bool,
    /// Right-click a link to another place in a PDF: a card shows where it
    /// goes (Settings › Reading › Link previews). On by default.
    pub link_preview: bool,
    /// Look up the selection on the web from the page menu (Settings ›
    /// Reading › Look up).
    pub lookup: bool,
    /// The sites listed (`lookup::Site` ids), in any order.
    pub lookup_sites: Vec<String>,
    /// The page menu's items turned off (`menu_prefs::ENTRIES` ids). Empty:
    /// everything shows, and so does any item a later release adds.
    pub page_menu_hidden: Vec<String>,
    /// The locked PDFs whose password the system's password store keeps, as
    /// `passwords::key`s. Never the passwords.
    pub saved_passwords: Vec<String>,
    /// Wikipedia and Wiktionary show in a card inside Kitab (Kitab asks the
    /// wiki itself) instead of the browser. Off until turned on.
    pub lookup_in_kitab: bool,
    /// Wikipedia and Wiktionary in this language, translations into it: a
    /// code from `lookup::LANGUAGES`, or "" for the computer's own.
    pub lookup_lang: String,
    /// Markdown's text size in percent (one of `MD_TEXT_SIZES`).
    pub md_text: u16,
    /// How a document is sized the first time it is opened.
    pub open_zoom: OpenZoom,
    /// Pages across for a document opened for the first time (Settings ›
    /// Reading); one opened before comes back as it was read (GitHub #68).
    pub open_spread: OpenSpread,
    /// A mouse wheel's notch turns a whole page (a pair side by side), as
    /// Next page does, rather than scrolling (GitHub #72). A touchpad
    /// still scrolls.
    pub wheel_turns_pages: bool,
    /// At Fit page, a page fills the window's height with nothing of the
    /// next or previous one showing: one page per screen (GitHub #80).
    pub fit_page_fills: bool,
    /// Clicks on the page's edges turn pages (GitHub #72).
    pub page_zones: PageZones,
    /// With page edge clicks on, a click in the middle of the page shows or
    /// hides everything around it, as Focus mode does. Off, it does nothing.
    pub middle_click_focus: bool,
    /// Kitab draws page previews for File Explorer (or the file manager).
    /// Off, those show the file type's icon instead (GitHub #97). Read by
    /// `kitab --thumbnail` itself, from this file.
    pub file_thumbnails: bool,
    /// What the tab bar's + does.
    pub new_tab: NewTab,
    pub startup: Startup,
    /// Follow the system's light or dark mode with `light_theme` / `dark_theme`.
    pub system_theme: bool,
    pub light_theme: String,
    pub dark_theme: String,
    /// The font for code and the Markdown editor; empty for the system's own.
    pub code_font: String,
    /// The font for text, JSON, log and other files in the editor; empty
    /// for the code font.
    pub text_font: String,
    /// Their text size, in points.
    pub text_size: f32,
    /// The sidebar's width in px, as the reader dragged it.
    pub sidebar_width: f32,
    /// The interface's language: a code from `i18n::languages()`, or "system".
    pub language: String,
    /// Comics read right to left (manga): the first page on the right.
    pub comic_rtl: bool,
    /// Going on past the last page offers the next file in the folder, and
    /// a second press opens it (GitHub #9).
    pub next_book: bool,
    /// A comic in a series goes straight on to its next chapter past its
    /// last page (GitHub #60).
    pub next_chapter: bool,
    /// Show a PDF's own page labels (i, ii, 1…) instead of plain page
    /// numbers, where it has them.
    pub page_labels: bool,
    pub page_colour: PageColour,
    /// The colour Toggle page colour (Shift+I) turns back to from "As the
    /// file has them": the last other one chosen.
    pub page_colour_back: PageColour,
    /// How far a notch of the mouse wheel scrolls the pages (Settings ›
    /// Reading › Smooth scrolling).
    pub wheel_step: WheelStep,
    /// Pixels between the pages of a comic (Settings › Reading › Comics),
    /// so webtoon strips can read as one image. PDFs and the rest keep theirs.
    pub comic_gap: u16,
    /// Pixels between two pages side by side (Two pages, Book view and
    /// presentation; GitHub #67). None by default: they meet at the spine.
    pub spread_gap: u16,
    /// Pixels between a book's pages and the window's edges, and between
    /// one page and the next (Settings › Reading › Books, GitHub #71). The
    /// book's own margins are inside the page, apart from this.
    pub book_edge: u16,
    /// Settings › Appearance › Sidebar: with the sidebar closed, resting the
    /// pointer on its button or the window's left edge shows it over the
    /// page until the pointer leaves (GitHub #62). Off by default.
    pub sidebar_peek: bool,
    /// Settings › Reading › Sharper text (PDF and XPS), off by default.
    pub darker_text: bool,
    /// The wheel over the dock's page track scrolls the way the page does
    /// (up goes back), instead of turning it like a dial (up moves on).
    pub track_wheel_like_page: bool,
    /// Scrolling the wheel for a few seconds without stopping moves further
    /// with each notch (Settings › Reading › Smooth scrolling).
    pub wheel_speed_up: bool,
    /// Page colour › Custom: what white paper becomes, as "#RRGGBB".
    pub page_colour_custom: String,
    /// The main window's last place (none before the first close).
    pub window: Option<WindowPlace>,
}

impl Settings {
    /// Which preset these settings match, if any.
    pub fn layout(&self) -> Layout {
        let full = self.animations
            && !self.flat
            && !self.dock_compact
            && self.page_nav == PageNav::Scrubber
            && self.dock_idle == DockIdle::Stay;
        let minimal = !self.animations
            && self.flat
            && self.dock_compact
            && self.page_nav == PageNav::Counter
            && self.dock_idle == DockIdle::Stay;
        if full {
            Layout::Full
        } else if minimal {
            Layout::Minimal
        } else {
            Layout::Custom
        }
    }

    /// Apply a preset; theme, accent, density, tabs and the dock position stay.
    pub fn apply_layout(&mut self, layout: Layout) {
        match layout {
            Layout::Full => {
                self.animations = true;
                self.flat = false;
                self.dock_compact = false;
                self.page_nav = PageNav::Scrubber;
                self.dock_idle = DockIdle::Stay;
                self.sidebar = true;
            }
            Layout::Minimal => {
                self.animations = false;
                self.flat = true;
                self.dock_compact = true;
                self.page_nav = PageNav::Counter;
                self.dock_idle = DockIdle::Stay;
                self.sidebar = false;
            }
            Layout::Custom => {}
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "dark".into(),
            density: Density::Compact,
            accent: Accent::default(),
            page_nav: PageNav::default(),
            page_corners: PageCorners::default(),
            animations: true,
            dock: DockAt::default(),
            dock_idle: DockIdle::Stay,
            tabs: TabsAt::default(),
            minimal: MinimalHides::default(),
            sidebar: true,
            flat: false,
            dock_compact: false,
            code_theme: CodeTheme::Kitab,
            book_text: BOOK_TEXT_DEFAULT,
            book_style: kitab_core::BookStyle::DEFAULT,
            book_font: String::new(),
            markup: true,
            file_info: true,
            dock_hidden: false,
            file_info_folded: false,
            toolbar: crate::toolbar::Toolbar::default(),
            toolbar_tip_seen: false,
            context_menu: None,
            status_items: StatusItems::default(),
            update_check: true,
            auto_update: true,
            skipped_update: String::new(),
            auto_update_tried: String::new(),
            scroll_bar: true,
            scroll_bar_fade: false,
            smooth_scroll: true,
            scroll_60hz: false,
            tab_count: false,
            tab_arrows: true,
            tab_limit: None,
            tab_memory: None,
            menu_bar: false,
            menu_button: false,
            doc_icons: kitab_os::assoc::IconStyle::Classic,
            read_aloud: ReadAloud::default(),
            home_layout: HomeLayout::Covers,
            cover_size: CoverSize::Medium,
            home_stats: true,
            home_continue: true,
            home_progress: true,
            home_file_names: false,
            shelf_sort: Default::default(),
            ui_scale: 100,
            toast_at: ToastAt::TopCenter,
            md_face: MdFace::System,
            md_font: String::new(),
            md_custom: false,
            private: false,
            link_preview: true,
            lookup: true,
            lookup_sites: crate::lookup::default_sites(),
            page_menu_hidden: Vec::new(),
            saved_passwords: Vec::new(),
            lookup_in_kitab: false,
            lookup_lang: String::new(),
            md_text: 100,
            open_zoom: OpenZoom::FitWidth,
            open_spread: OpenSpread::Single,
            wheel_turns_pages: false,
            fit_page_fills: false,
            page_zones: PageZones::Off,
            middle_click_focus: true,
            file_thumbnails: true,
            new_tab: NewTab::Home,
            startup: Startup::Restore,
            system_theme: false,
            light_theme: "light".into(),
            dark_theme: "dark".into(),
            code_font: String::new(),
            text_font: String::new(),
            text_size: TEXT_SIZE,
            sidebar_width: SIDEBAR_WIDTH,
            language: crate::i18n::SYSTEM.into(),
            comic_rtl: false,
            next_book: true,
            next_chapter: true,
            page_labels: true,
            page_colour: PageColour::Original,
            page_colour_back: PageColour::Dark,
            wheel_step: WheelStep::Normal,
            comic_gap: COMIC_GAP_DEFAULT,
            spread_gap: SPREAD_GAP_DEFAULT,
            book_edge: BOOK_EDGE_DEFAULT,
            sidebar_peek: false,
            darker_text: false,
            track_wheel_like_page: false,
            wheel_speed_up: false,
            page_colour_custom: PAGE_COLOUR_CUSTOM.into(),
            window: None,
        }
    }
}

/// The file's shape. Every field is optional on read.
#[derive(Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
struct File {
    version: u32,
    theme: String,
    density: DensityName,
    /// `"theme"`, a preset id (`"emerald"`) or a hex colour (`"#10B981"`).
    accent: String,
    page_navigator: PageNav,
    page_corners: PageCorners,
    animations: bool,
    dock: DockAt,
    /// `"stay"`, `"fade"` or `"hide"`. Missing (an older file): from `dock_fade`.
    #[serde(default)]
    dock_idle: Option<DockIdle>,
    /// Before `dock_idle`: true hid the dock. Still written (as true for
    /// fade or hide) so an older Kitab keeps the dock out of the way.
    dock_fade: bool,
    tabs: TabsAt,
    minimal: MinimalHides,
    sidebar_open: bool,
    flat: bool,
    dock_compact: bool,
    /// A `CodeTheme` id ("kitab", "github", …).
    code_colours: String,
    /// Points.
    book_text_size: f32,
    /// "book", "serif", "sans" or "mono".
    book_face: String,
    /// Newer than 1.61.0, like `md_font`: an older Kitab ignores them and
    /// sets books in `book_face`, "book" with a font of your own.
    book_font: String,
    book_custom: bool,
    /// Line height in text sizes; null keeps the book's.
    book_line_spacing: Option<f32>,
    /// Page margins in em; null keeps the book's.
    book_margin: Option<f32>,
    markup_tools: bool,
    file_info_chip: bool,
    dock_hidden: bool,
    file_info_folded: bool,
    /// The buttons, in order. A file from before 1.3 has none: the old
    /// switches below stand for it. Missing means None here, not the
    /// struct default's Some (which would skip the old switches).
    #[serde(default)]
    toolbar: Option<crate::toolbar::Toolbar>,
    toolbar_tip_seen: bool,
    #[serde(default)]
    context_menu: Option<bool>,
    /// Still written (from `toolbar`) so an older Kitab shows the same buttons.
    dock_items: DockItems,
    status_items: StatusItems,
    title_items: TitleItems,
    check_for_updates: bool,
    install_updates: bool,
    skipped_update: String,
    auto_update_tried: String,
    scroll_bar: bool,
    scroll_bar_fade: bool,
    smooth_scroll: bool,
    scroll_60hz: bool,
    tab_count: bool,
    tab_arrows: bool,
    tab_limit: Option<u16>,
    tab_memory: Option<u16>,
    menu_bar: bool,
    menu_button: bool,
    /// An `IconStyle` id; "" (older files) is Classic.
    doc_icons: String,
    read_aloud: ReadAloud,
    home_layout: HomeLayout,
    cover_size: CoverSize,
    home_stats: bool,
    home_continue: bool,
    home_progress: bool,
    /// Newer than 1.9.0, like `md_font`: an older Kitab ignores them.
    home_file_names: bool,
    /// Strings, not an enum: a sort a newer Kitab adds can't fail the file.
    shelf_sort: std::collections::BTreeMap<String, String>,
    ui_scale: u16,
    toast_at: ToastAt,
    md_face: MdFace,
    /// Newer than 1.7.0: an older Kitab ignores them (a new `md_face` variant
    /// would make it reset every setting).
    md_font: String,
    md_custom: bool,
    /// Newer than 1.7.1, like `md_font`: an older Kitab ignores them.
    private: bool,
    link_preview: bool,
    lookup: bool,
    lookup_sites: Vec<String>,
    page_menu_hidden: Vec<String>,
    saved_passwords: Vec<String>,
    lookup_in_kitab: bool,
    lookup_lang: String,
    /// Percent.
    md_text_size: u16,
    open_zoom: OpenZoom,
    open_spread: OpenSpread,
    wheel_turns_pages: bool,
    fit_page_fills: bool,
    page_zones: PageZones,
    middle_click_focus: bool,
    file_thumbnails: bool,
    new_tab: NewTab,
    startup: Startup,
    system_theme: bool,
    light_theme: String,
    dark_theme: String,
    code_font: String,
    /// Newer than 1.8.3: an older Kitab ignores them.
    text_font: String,
    text_size: f32,
    /// Newer than 1.40: an older Kitab ignores it.
    sidebar_width: f32,
    /// "system" or a language code ("zh-CN").
    language: String,
    comic_rtl: bool,
    next_book: bool,
    next_chapter: bool,
    page_labels: bool,
    page_colour: PageColour,
    page_colour_back: PageColour,
    wheel_step: WheelStep,
    comic_gap: u16,
    spread_gap: u16,
    /// Newer than 1.30.3: an older Kitab ignores it.
    book_edge: u16,
    /// Newer than 1.30.3: an older Kitab ignores it.
    sidebar_peek: bool,
    /// Newer than 1.12.0: an older Kitab ignores it.
    darker_text: bool,
    /// Newer than 1.20.1: an older Kitab ignores them.
    track_wheel_like_page: bool,
    wheel_speed_up: bool,
    page_colour_custom: String,
    window: Option<WindowPlace>,
}

/// A built-in or user theme id, or `fallback` for one Kitab can't have.
fn theme_id(id: String, fallback: &str) -> String {
    if crate::themes::is_known_id(&id) {
        id
    } else {
        fallback.into()
    }
}

fn face_name(f: kitab_core::BookFace) -> &'static str {
    use kitab_core::BookFace::*;
    match f {
        Book => "book",
        Serif => "serif",
        Sans => "sans",
        Mono => "mono",
        // Said by `book_custom`: an older Kitab reads this one.
        Other(_) => "book",
    }
}

/// Book typography from settings.json; a value out of range falls back to
/// the book's own.
fn book_style_from(face: &str, line: Option<f32>, margin: Option<f32>) -> kitab_core::BookStyle {
    use kitab_core::{BookFace, BookStyle};
    let face = match face {
        "serif" => BookFace::Serif,
        "sans" => BookFace::Sans,
        "mono" => BookFace::Mono,
        _ => BookFace::Book,
    };
    let line =
        line.filter(|v| v.is_finite() && (BookStyle::LINE_MIN..=BookStyle::LINE_MAX).contains(v));
    let margin = margin.filter(|v| v.is_finite() && (0.0..=BookStyle::MARGIN_MAX).contains(v));
    BookStyle {
        face,
        line_spacing: line,
        margin,
        ..BookStyle::DEFAULT
    }
}

/// Text and data files' size in the editor, in points, and its range.
pub const TEXT_SIZE: f32 = 14.0;
/// The sidebar's width: as it opens, and how far a drag can take it.
pub const SIDEBAR_WIDTH: f32 = 260.0;
pub const SIDEBAR_WIDTH_MIN: f32 = 200.0;
pub const SIDEBAR_WIDTH_MAX: f32 = 480.0;
/// The limits on tabs Settings offers, and the one a limit starts at.
pub const TAB_LIMITS: [u16; 5] = [10, 20, 30, 50, 100];
pub const TAB_LIMIT: u16 = 30;
/// The least a hand-edited file can ask for: room for the pinned tabs, the
/// one showing and the split view's.
const TAB_LIMIT_MIN: u16 = 5;
pub const TEXT_SIZE_MIN: f32 = 9.0;
pub const TEXT_SIZE_MAX: f32 = 32.0;

/// Books open at this text size (12 pt reads as 16 px at 100 %).
pub const BOOK_TEXT_DEFAULT: f32 = 12.0;

/// A text size Kitab offers; a hand-edited or broken value falls back.
pub fn clamp_book_text(pt: f32) -> f32 {
    use kitab_core::BookLayout;
    if pt.is_finite() {
        pt.clamp(BookLayout::EM_MIN, BookLayout::EM_MAX)
    } else {
        BOOK_TEXT_DEFAULT
    }
}

impl Default for File {
    fn default() -> Self {
        Settings::default().into()
    }
}

impl From<Settings> for File {
    fn from(s: Settings) -> Self {
        Self {
            version: SETTINGS_VERSION,
            theme: s.theme,
            density: s.density.into(),
            accent: s.accent.id(),
            page_navigator: s.page_nav,
            page_corners: s.page_corners,
            animations: s.animations,
            dock: s.dock,
            dock_idle: Some(s.dock_idle),
            dock_fade: s.dock_idle != DockIdle::Stay,
            tabs: s.tabs,
            minimal: s.minimal,
            sidebar_open: s.sidebar,
            flat: s.flat,
            dock_compact: s.dock_compact,
            code_colours: s.code_theme.id().to_string(),
            book_text_size: s.book_text,
            book_face: face_name(s.book_style.face).into(),
            book_custom: matches!(s.book_style.face, kitab_core::BookFace::Other(_)),
            book_font: s.book_font,
            book_line_spacing: s.book_style.line_spacing,
            book_margin: s.book_style.margin,
            markup_tools: s.markup,
            file_info_chip: s.file_info,
            dock_hidden: s.dock_hidden,
            file_info_folded: s.file_info_folded,
            toolbar: Some(s.toolbar.clone()),
            toolbar_tip_seen: s.toolbar_tip_seen,
            context_menu: s.context_menu,
            dock_items: s.toolbar.to_items().0,
            status_items: s.status_items,
            title_items: s.toolbar.to_items().1,
            check_for_updates: s.update_check,
            install_updates: s.auto_update,
            skipped_update: s.skipped_update,
            auto_update_tried: s.auto_update_tried,
            scroll_bar: s.scroll_bar,
            scroll_bar_fade: s.scroll_bar_fade,
            smooth_scroll: s.smooth_scroll,
            scroll_60hz: s.scroll_60hz,
            tab_count: s.tab_count,
            tab_arrows: s.tab_arrows,
            tab_limit: s.tab_limit,
            tab_memory: s.tab_memory,
            menu_bar: s.menu_bar,
            menu_button: s.menu_button,
            doc_icons: s.doc_icons.id().to_string(),
            read_aloud: s.read_aloud,
            home_layout: s.home_layout,
            cover_size: s.cover_size,
            home_stats: s.home_stats,
            home_continue: s.home_continue,
            home_progress: s.home_progress,
            home_file_names: s.home_file_names,
            shelf_sort: s.shelf_sort,
            ui_scale: s.ui_scale,
            toast_at: s.toast_at,
            md_face: s.md_face,
            md_font: s.md_font,
            md_custom: s.md_custom,
            private: s.private,
            link_preview: s.link_preview,
            lookup: s.lookup,
            lookup_sites: s.lookup_sites,
            page_menu_hidden: s.page_menu_hidden,
            saved_passwords: s.saved_passwords,
            lookup_in_kitab: s.lookup_in_kitab,
            lookup_lang: s.lookup_lang,
            md_text_size: s.md_text,
            open_zoom: s.open_zoom,
            open_spread: s.open_spread,
            wheel_turns_pages: s.wheel_turns_pages,
            fit_page_fills: s.fit_page_fills,
            page_zones: s.page_zones,
            middle_click_focus: s.middle_click_focus,
            file_thumbnails: s.file_thumbnails,
            new_tab: s.new_tab,
            startup: s.startup,
            system_theme: s.system_theme,
            light_theme: s.light_theme,
            dark_theme: s.dark_theme,
            code_font: s.code_font,
            text_font: s.text_font,
            text_size: s.text_size,
            sidebar_width: s.sidebar_width,
            language: s.language,
            comic_rtl: s.comic_rtl,
            next_book: s.next_book,
            next_chapter: s.next_chapter,
            page_labels: s.page_labels,
            page_colour: s.page_colour,
            page_colour_back: s.page_colour_back,
            wheel_step: s.wheel_step,
            comic_gap: s.comic_gap,
            spread_gap: s.spread_gap,
            book_edge: s.book_edge,
            sidebar_peek: s.sidebar_peek,
            darker_text: s.darker_text,
            track_wheel_like_page: s.track_wheel_like_page,
            wheel_speed_up: s.wheel_speed_up,
            page_colour_custom: s.page_colour_custom.clone(),
            window: s.window,
        }
    }
}

impl Settings {
    /// Parse `settings.json`. A value that doesn't parse (say, an unknown
    /// navigator name) fails the whole file, and the caller keeps the last good
    /// settings (PLAN.md §3.6).
    pub fn from_json(text: &str) -> Result<Self, String> {
        let f: File = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let theme = if crate::themes::is_known_id(&f.theme) {
            f.theme
        } else {
            Settings::default().theme
        };
        Ok(Self {
            theme,
            density: f.density.into(),
            // An accent Kitab doesn't know falls back to the theme's.
            accent: Accent::parse(&f.accent).unwrap_or_default(),
            page_nav: f.page_navigator,
            page_corners: f.page_corners,
            animations: f.animations,
            dock: f.dock,
            dock_idle: f.dock_idle.unwrap_or(if f.dock_fade {
                DockIdle::Hide
            } else {
                DockIdle::Stay
            }),
            tabs: f.tabs,
            minimal: f.minimal,
            sidebar: f.sidebar_open,
            flat: f.flat,
            dock_compact: f.dock_compact,
            // A palette Kitab doesn't know falls back to the theme's colours.
            code_theme: CodeTheme::from_id(&f.code_colours).unwrap_or_default(),
            book_text: clamp_book_text(f.book_text_size),
            book_style: {
                let own = f
                    .book_custom
                    .then(|| kitab_core::FontName::new(&f.book_font));
                let mut style = book_style_from(&f.book_face, f.book_line_spacing, f.book_margin);
                if let Some(name) = own.flatten() {
                    style.face = kitab_core::BookFace::Other(name);
                }
                style
            },
            book_font: f
                .book_font
                .chars()
                .take(kitab_core::FontName::MAX)
                .collect(),
            markup: f.markup_tools,
            file_info: f.file_info_chip,
            dock_hidden: f.dock_hidden,
            file_info_folded: f.file_info_folded,
            toolbar: f
                .toolbar
                .unwrap_or_else(|| crate::toolbar::Toolbar::from_items(f.dock_items, f.title_items))
                .normalized(),
            toolbar_tip_seen: f.toolbar_tip_seen,
            context_menu: f.context_menu,
            status_items: f.status_items,
            update_check: f.check_for_updates,
            auto_update: f.install_updates,
            skipped_update: f.skipped_update.chars().take(32).collect(),
            auto_update_tried: f.auto_update_tried.chars().take(32).collect(),
            scroll_bar: f.scroll_bar,
            scroll_bar_fade: f.scroll_bar_fade,
            smooth_scroll: f.smooth_scroll,
            scroll_60hz: f.scroll_60hz,
            tab_count: f.tab_count,
            tab_arrows: f.tab_arrows,
            tab_limit: f.tab_limit.map(|n| n.max(TAB_LIMIT_MIN)),
            tab_memory: f.tab_memory.map(|n| n.max(TAB_LIMIT_MIN)),
            menu_bar: f.menu_bar,
            menu_button: f.menu_button,
            doc_icons: kitab_os::assoc::IconStyle::from_id(&f.doc_icons).unwrap_or_default(),
            read_aloud: f.read_aloud.clamped(),
            home_layout: f.home_layout,
            cover_size: f.cover_size,
            home_stats: f.home_stats,
            home_continue: f.home_continue,
            home_progress: f.home_progress,
            home_file_names: f.home_file_names,
            shelf_sort: f.shelf_sort,
            ui_scale: if UI_SCALES.contains(&f.ui_scale) {
                f.ui_scale
            } else {
                100
            },
            toast_at: f.toast_at,
            md_face: f.md_face,
            md_font: f.md_font.chars().take(200).collect(),
            md_custom: f.md_custom,
            private: f.private,
            link_preview: f.link_preview,
            lookup: f.lookup,
            lookup_sites: f
                .lookup_sites
                .into_iter()
                .filter(|id| crate::lookup::Site::from_id(id).is_some())
                .collect(),
            saved_passwords: f.saved_passwords,
            page_menu_hidden: f
                .page_menu_hidden
                .into_iter()
                .filter(|id| crate::menu_prefs::known(id))
                .collect(),
            lookup_in_kitab: f.lookup_in_kitab,
            lookup_lang: if crate::lookup::LANGUAGES
                .iter()
                .any(|(c, _)| *c == f.lookup_lang)
            {
                f.lookup_lang
            } else {
                String::new()
            },
            // A size Kitab doesn't offer (hand-edited, older file) is 100 %.
            md_text: if MD_TEXT_SIZES.contains(&f.md_text_size) {
                f.md_text_size
            } else {
                100
            },
            open_zoom: f.open_zoom,
            open_spread: f.open_spread,
            wheel_turns_pages: f.wheel_turns_pages,
            fit_page_fills: f.fit_page_fills,
            page_zones: f.page_zones,
            middle_click_focus: f.middle_click_focus,
            file_thumbnails: f.file_thumbnails,
            new_tab: f.new_tab,
            startup: f.startup,
            system_theme: f.system_theme,
            light_theme: theme_id(f.light_theme, "light"),
            dark_theme: theme_id(f.dark_theme, "dark"),
            code_font: f.code_font.chars().take(200).collect(),
            text_font: f.text_font.chars().take(200).collect(),
            text_size: if f.text_size.is_finite() {
                f.text_size.clamp(TEXT_SIZE_MIN, TEXT_SIZE_MAX)
            } else {
                TEXT_SIZE
            },
            sidebar_width: if f.sidebar_width.is_finite() {
                f.sidebar_width.clamp(SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX)
            } else {
                SIDEBAR_WIDTH
            },
            // A language Kitab doesn't have (hand-edited, a newer file)
            // follows the system.
            language: if crate::i18n::languages()
                .iter()
                .any(|l| l.code == f.language)
            {
                f.language
            } else {
                crate::i18n::SYSTEM.into()
            },
            comic_rtl: f.comic_rtl,
            next_book: f.next_book,
            next_chapter: f.next_chapter,
            page_labels: f.page_labels,
            page_colour: f.page_colour,
            page_colour_back: if f.page_colour_back == PageColour::Original {
                PageColour::Dark
            } else {
                f.page_colour_back
            },
            wheel_step: f.wheel_step,
            comic_gap: f.comic_gap.min(COMIC_GAP_MAX),
            spread_gap: f.spread_gap.min(COMIC_GAP_MAX),
            book_edge: f.book_edge.min(BOOK_EDGE_DEFAULT),
            sidebar_peek: f.sidebar_peek,
            darker_text: f.darker_text,
            track_wheel_like_page: f.track_wheel_like_page,
            wheel_speed_up: f.wheel_speed_up,
            page_colour_custom: if kitab_theme::markup::parse_hex(&f.page_colour_custom).is_some() {
                f.page_colour_custom
            } else {
                PAGE_COLOUR_CUSTOM.into()
            },
            window: f.window,
        })
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(&File::from(self.clone())).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A settings file from 1.2 (no `toolbar`, the old switches) keeps its
    /// buttons where they were: Read aloud up top stays up top.
    #[test]
    fn old_button_switches_become_the_toolbar() {
        use crate::toolbar::Tool;
        let s = Settings::from_json(
            r#"{"title_items":{"sidebar":false,"history":false,"zoom":false,"fit":false,"find":true,
                               "markup":false,"rotate":false,"bookmark":false,"minimal":false,
                               "print":false,"password":false,"read_aloud":true,"more":true,"open":false},
                "dock_items":{"sidebar":false,"history":true,"zoom":true,"fit":false,"find":true,
                              "markup":false,"rotate":false,"bookmark":false,"read_aloud":true,
                              "minimal":false,"print":false,"password":false}}"#,
        )
        .unwrap();
        assert_eq!(s.toolbar.title, [Tool::Find, Tool::ReadAloud, Tool::More]);
        assert_eq!(s.toolbar.dock, [Tool::History, Tool::Zoom]);
        // A file with a toolbar uses it as it is.
        let t = Settings::from_json(r#"{"toolbar":{"title":["more"],"dock":["find"]}}"#).unwrap();
        assert_eq!(t.toolbar.title, [Tool::More]);
        assert_eq!(t.toolbar.dock, [Tool::Find]);
    }

    #[test]
    fn round_trips() {
        let s = Settings {
            theme: "nord".into(),
            density: Density::Standard,
            accent: Accent::Preset(kitab_theme::AccentPreset::Emerald),
            page_nav: PageNav::Stepper,
            page_corners: PageCorners::Round,
            animations: false,
            dock: DockAt::Right,
            dock_idle: DockIdle::Fade,
            tabs: TabsAt::Sidebar,
            minimal: MinimalHides {
                tabs: true,
                sidebar: false,
                dock: true,
                page_navigator: false,
                full_screen: false,
                corner: false,
            },
            sidebar: false,
            flat: true,
            dock_compact: true,
            code_theme: CodeTheme::Dracula,
            book_text: 15.0,
            book_style: kitab_core::BookStyle {
                face: kitab_core::BookFace::Sans,
                line_spacing: Some(1.6),
                margin: Some(2.5),
                ..kitab_core::BookStyle::DEFAULT
            },
            book_font: "Literata".into(),
            markup: false,
            file_info: false,
            dock_hidden: true,
            file_info_folded: true,
            toolbar: crate::toolbar::Toolbar {
                title: vec![crate::toolbar::Tool::Zoom, crate::toolbar::Tool::TwoPages],
                dock: vec![crate::toolbar::Tool::Bookmark, crate::toolbar::Tool::More],
                dock_align: crate::toolbar::DockAlign::End,
            },
            toolbar_tip_seen: true,
            context_menu: Some(false),
            status_items: StatusItems {
                zoom: true,
                words: false,
                ..StatusItems::default()
            },
            update_check: false,
            auto_update: false,
            skipped_update: "0.2.0".into(),
            auto_update_tried: "0.3.0".into(),
            scroll_bar: false,
            scroll_bar_fade: true,
            smooth_scroll: false,
            scroll_60hz: true,
            tab_count: true,
            tab_arrows: false,
            tab_limit: Some(30),
            tab_memory: Some(50),
            menu_bar: true,
            menu_button: true,
            doc_icons: kitab_os::assoc::IconStyle::DarkModern,
            read_aloud: ReadAloud {
                voice: "MSTTS_V110_enUS_ZiraM".into(),
                voice_name: "Microsoft Zira".into(),
                rate: 1.5,
                pitch: 0.8,
                follow: false,
            },
            home_layout: HomeLayout::List,
            cover_size: CoverSize::Large,
            home_stats: false,
            home_continue: false,
            home_progress: false,
            home_file_names: true,
            shelf_sort: [("all".to_string(), "title".to_string())].into(),
            ui_scale: 125,
            toast_at: ToastAt::BottomRight,
            md_face: MdFace::Mono,
            md_font: "Literata".into(),
            md_custom: true,
            private: true,
            link_preview: false,
            lookup: false,
            lookup_sites: vec!["bing".into(), "deepl".into()],
            page_menu_hidden: vec!["merge".into(), "tools".into()],
            saved_passwords: vec!["a1".into()],
            lookup_in_kitab: true,
            lookup_lang: "ja".into(),
            md_text: 175,
            open_zoom: OpenZoom::FitPage,
            open_spread: OpenSpread::Book,
            wheel_turns_pages: true,
            fit_page_fills: true,
            page_zones: PageZones::Comics,
            middle_click_focus: false,
            file_thumbnails: false,
            new_tab: NewTab::OpenFile,
            startup: Startup::LastFile,
            system_theme: true,
            light_theme: "paper".into(),
            dark_theme: "nord".into(),
            code_font: "Cascadia Code".into(),
            text_font: "Consolas".into(),
            text_size: 17.0,
            sidebar_width: 320.0,
            language: "zh-TW".into(),
            comic_rtl: true,
            next_book: false,
            next_chapter: false,
            page_labels: false,
            page_colour: PageColour::Dark,
            page_colour_back: PageColour::Grey,
            wheel_step: WheelStep::Short,
            comic_gap: 0,
            spread_gap: 10,
            book_edge: 0,
            sidebar_peek: true,
            darker_text: true,
            track_wheel_like_page: true,
            wheel_speed_up: true,
            page_colour_custom: kitab_theme::paper::PRESETS[2].1.into(),
            window: Some(WindowPlace {
                x: 40.0,
                y: 30.0,
                w: 1200.0,
                h: 800.0,
                maximized: true,
                raw: Some([10, 20, 1210, 820]),
            }),
        };
        assert_eq!(Settings::from_json(&s.to_json()), Ok(s));
    }

    #[test]
    fn the_page_menu_shows_everything_until_items_are_turned_off() {
        assert!(Settings::default().page_menu_hidden.is_empty());
        let s = Settings::from_json(r#"{"md_face": "serif"}"#).expect("parses");
        assert!(s.page_menu_hidden.is_empty(), "a file from before it");
        // Ids this Kitab doesn't know are dropped.
        let s = Settings::from_json(r#"{"page_menu_hidden": ["merge", "gone"]}"#).expect("parses");
        assert_eq!(s.page_menu_hidden, ["merge"]);
    }

    #[test]
    fn book_typography_out_of_range_falls_back() {
        let s = Settings::from_json(
            r#"{"book_face": "comic", "book_line_spacing": 40, "book_margin": -1}"#,
        )
        .expect("parses");
        assert_eq!(s.book_style, kitab_core::BookStyle::DEFAULT);
        let s = Settings::from_json(r#"{"book_face": "serif", "book_line_spacing": 1.5}"#)
            .expect("parses");
        assert_eq!(s.book_style.face, kitab_core::BookFace::Serif);
        assert_eq!(s.book_style.line_spacing, Some(1.5));
    }

    /// GitHub #220.
    #[test]
    fn a_books_own_font_is_kept_and_older_kitabs_read_the_file() {
        use kitab_core::BookFace;
        let name = kitab_core::FontName::new("Literata").expect("a name");
        let mut s = Settings {
            book_font: "Literata".into(),
            ..Settings::default()
        };
        s.book_style.face = BookFace::Other(name);
        let saved: serde_json::Value = serde_json::from_str(&s.to_json()).expect("json");
        assert_eq!(saved["book_face"], "book", "a name every Kitab knows");
        assert_eq!(Settings::from_json(&s.to_json()).expect("parses"), s);
        // A preset again: the font is still there to go back to.
        s.book_style.face = BookFace::Serif;
        let again = Settings::from_json(&s.to_json()).expect("parses");
        assert_eq!(again.book_style.face, BookFace::Serif);
        assert_eq!(again.book_font, "Literata");
        let s = Settings::from_json(r#"{"book_custom": true}"#).expect("parses");
        assert_eq!(s.book_style.face, BookFace::Book, "no font named");
    }

    #[test]
    fn book_text_is_kept_in_range() {
        let s = Settings::from_json(r#"{"book_text_size": 400}"#).expect("parses");
        assert_eq!(s.book_text, kitab_core::BookLayout::EM_MAX);
        let s = Settings::from_json(r#"{"book_text_size": 1}"#).expect("parses");
        assert_eq!(s.book_text, kitab_core::BookLayout::EM_MIN);
        assert_eq!(Settings::default().book_text, BOOK_TEXT_DEFAULT);
    }

    #[test]
    fn shelf_sorts_from_a_newer_kitab_fall_back() {
        use crate::library::{ShelfKind, ShelfSort};
        let s = Settings::from_json(
            r#"{"shelf_sort": {"all": "title", "collection-3": "by-colour"}, "home_file_names": true}"#,
        )
        .expect("an unknown sort doesn't fail the file");
        assert!(s.home_file_names);
        assert_eq!(s.shelf_sort.get("all").map(String::as_str), Some("title"));
        assert_eq!(ShelfSort::from_id("title"), ShelfSort::Title);
        assert_eq!(ShelfSort::from_id("by-colour"), ShelfSort::Opened);
        assert_eq!(ShelfKind::Recent.sort_key(), None);
        assert_eq!(
            ShelfKind::Collection(3).sort_key().as_deref(),
            Some("collection-3")
        );
        assert!(!Settings::default().home_file_names);
    }

    #[test]
    fn a_middle_click_still_shows_and_hides_unless_turned_off() {
        // Settings saved before this switch keep what a middle click did.
        assert!(
            Settings::from_json("{}")
                .expect("parses")
                .middle_click_focus
        );
        let s = Settings::from_json(r#"{"middle_click_focus": false}"#).expect("parses");
        assert!(!s.middle_click_focus);
    }

    #[test]
    fn file_previews_stay_on_unless_turned_off() {
        assert!(Settings::from_json("{}").expect("parses").file_thumbnails);
        let s = Settings::from_json(r#"{"file_thumbnails": false}"#).expect("parses");
        assert!(!s.file_thumbnails);
    }

    #[test]
    fn home_progress_is_on_unless_turned_off() {
        // Settings saved before this field existed keep showing the bars.
        assert!(Settings::from_json("{}").expect("parses").home_progress);
        let s = Settings::from_json(r#"{"home_progress": false}"#).expect("parses");
        assert!(!s.home_progress);
    }

    #[test]
    fn look_up_is_in_the_menu_but_the_card_waits_to_be_turned_on() {
        // A new install, and a file from before Look up existed.
        for s in [
            Settings::default(),
            Settings::from_json(r#"{"md_face": "serif"}"#).expect("parses"),
        ] {
            assert!(!s.private, "Private reading starts off");
            assert!(s.link_preview, "Link previews start on");
            assert!(s.lookup);
            assert!(!s.lookup_in_kitab);
            assert_eq!(s.lookup_sites, crate::lookup::default_sites());
            assert_eq!(s.lookup_lang, "");
        }
        // Unknown sites and languages in the file are dropped.
        let s = Settings::from_json(
            r#"{"lookup_sites": ["google", "evil"], "lookup_lang": "xx", "lookup_in_kitab": true}"#,
        )
        .expect("parses");
        assert_eq!(s.lookup_sites, ["google"]);
        assert_eq!(s.lookup_lang, "");
        assert!(s.lookup_in_kitab);
    }

    #[test]
    fn markdown_font_is_kept_and_older_files_have_none() {
        // A file from 1.7.0 or older reads Markdown in its preset.
        let s = Settings::from_json(r#"{"md_face": "serif"}"#).expect("parses");
        assert_eq!(
            (s.md_face, s.md_custom, s.md_font.as_str()),
            (MdFace::Serif, false, "")
        );
        let s =
            Settings::from_json(r#"{"md_face": "mono", "md_font": "Literata", "md_custom": true}"#)
                .expect("parses");
        assert!(s.md_custom);
        assert_eq!(s.md_font, "Literata");
        // md_face stays a preset an older Kitab knows, so it can still read
        // the whole file (an unknown variant would reset every setting).
        let saved: serde_json::Value = serde_json::from_str(&s.to_json()).expect("json");
        assert_eq!(saved["md_face"], "mono");
        assert_eq!(saved["md_font"], "Literata");
        // A hand-edited name past 200 characters is cut.
        let long = format!(r#"{{"md_font": "{}"}}"#, "x".repeat(500));
        assert_eq!(
            Settings::from_json(&long).expect("parses").md_font.len(),
            200
        );
    }

    #[test]
    fn md_text_defaults_to_100_and_falls_back() {
        // Settings saved before this field existed read Markdown as before.
        assert_eq!(Settings::from_json("{}").expect("parses").md_text, 100);
        assert_eq!(Settings::default().md_text, 100);
        let s = Settings::from_json(r#"{"md_text_size": 200}"#).expect("parses");
        assert_eq!(s.md_text, 200);
        let s = Settings::from_json(r#"{"md_text_size": 9000}"#).expect("parses");
        assert_eq!(s.md_text, 100);
    }

    #[test]
    fn layout_presets_round_trip() {
        let mut s = Settings::default();
        assert_eq!(s.layout(), Layout::Full);
        s.apply_layout(Layout::Minimal);
        assert_eq!(s.layout(), Layout::Minimal);
        assert!(!s.animations && s.flat && s.dock_compact);
        s.page_nav = PageNav::Stepper;
        assert_eq!(s.layout(), Layout::Custom);
        s.apply_layout(Layout::Full);
        assert_eq!(s.layout(), Layout::Full);
    }

    #[test]
    fn missing_keys_take_defaults_and_unknown_keys_are_ignored() {
        let s = Settings::from_json(r#"{ "page_navigator": "counter", "future_key": 3 }"#)
            .expect("parses");
        assert_eq!(s.page_nav, PageNav::Counter);
        assert_eq!(s.page_corners, PageCorners::Square);
        assert_eq!(s.theme, "dark");
        assert_eq!(s.accent, Accent::default());
        assert_eq!(s.dock, DockAt::Bottom);
        assert_eq!(s.dock_idle, DockIdle::Stay);
        assert_eq!(s.tabs, TabsAt::Top);
    }

    #[test]
    fn old_dock_fade_becomes_hide() {
        let s = Settings::from_json(r#"{ "dock_fade": true }"#).expect("parses");
        assert_eq!(s.dock_idle, DockIdle::Hide);
        let s =
            Settings::from_json(r#"{ "dock_fade": true, "dock_idle": "fade" }"#).expect("parses");
        assert_eq!(s.dock_idle, DockIdle::Fade);
    }

    #[test]
    fn accent_presets_and_hex_round_trip() {
        let s = Settings::from_json(r#"{ "accent": "wine" }"#).expect("parses");
        assert_eq!(s.accent.id(), "wine");
        let s = Settings::from_json(r#"{ "accent": "not-a-colour" }"#).expect("parses");
        assert_eq!(s.accent, Accent::default());
    }

    #[test]
    fn unknown_theme_falls_back_and_bad_values_fail() {
        assert_eq!(
            Settings::from_json(r#"{ "theme": "neon" }"#).map(|s| s.theme),
            Ok("dark".into())
        );
        assert!(Settings::from_json(r#"{ "page_navigator": "wheel" }"#).is_err());
        assert!(Settings::from_json("not json").is_err());
    }
}
