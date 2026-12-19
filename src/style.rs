use crate::error::{Error, Result};
use crate::model::Status;
use crate::output::Format;
use crate::palette::{Palette, Rgb};

/// Whether pretty headings and `projects` prefixes use kitty text sizing: `auto` when the
/// terminal is kitty,
/// `always`, or `never`. Set by `TASKS_TEXT_SIZING` or config `[output] text_sizing`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextSizing {
    Auto,
    Always,
    Never,
}

impl TextSizing {
    pub fn parse(value: &str) -> Result<TextSizing> {
        match value {
            "auto" => Ok(TextSizing::Auto),
            "always" => Ok(TextSizing::Always),
            "never" => Ok(TextSizing::Never),
            other => Err(Error::Validation(format!(
                "text sizing must be auto, always, or never, got {other:?}"
            ))),
        }
    }
}

/// Scaling is on for pretty output with colour not turned off, and then `always`, or
/// `auto` on a kitty terminal (`TERM=xterm-kitty`) attached to stdout outside tmux.
/// Never on for JSON.
pub fn text_sizing_on(
    mode: TextSizing,
    format: Format,
    color: ColorMode,
    stdout_is_terminal: bool,
    painter_enabled: bool,
    term: Option<&str>,
    tmux: bool,
) -> bool {
    format == Format::Pretty
        && color != ColorMode::Never
        && match mode {
            TextSizing::Always => true,
            TextSizing::Never => false,
            TextSizing::Auto => {
                stdout_is_terminal && painter_enabled && term == Some("xterm-kitty") && !tmux
            }
        }
}

/// The style table for headings: each role names a scale, painted bold in its hue
/// (a lane in its project colour, a top-level goal in its goal hue). Later roles
/// extend it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    LaneHeading,
    GoalHeading,
}

/// One OSC 66 scale: `s=2` with fraction `n/d`.
#[derive(Debug, Clone, Copy)]
struct Scale {
    numerator: usize,
    denominator: usize,
}

impl Scale {
    fn word_width(self, word: &str) -> usize {
        (crate::ellipsis::display_cells(word) * self.numerator).div_ceil(self.denominator)
    }

    fn line_width(self, text: &str) -> Option<usize> {
        text.split_inclusive(' ').try_fold(0, |total, piece| {
            let (word, spaces) = heading_word(piece);
            let width = self.word_width(word);
            // Kitty's explicit width is limited to seven scaled cells.
            (width <= 7).then_some(total + 2 * width + spaces.len())
        })
    }
}

fn heading_word(piece: &str) -> (&str, &str) {
    let word = piece.trim_end_matches(' ');
    (word, &piece[word.len()..])
}

impl Role {
    fn scale(self) -> Scale {
        match self {
            // 1.5x
            Role::LaneHeading => Scale {
                numerator: 3,
                denominator: 4,
            },
            // 1.25x
            Role::GoalHeading => Scale {
                numerator: 5,
                denominator: 8,
            },
        }
    }
}

/// A fraction `n/d <= 1` of the `projects` prefix scale. Kitty draws it inside a block
/// [`PROJECT_SCALE`] rows tall, where `c` cells of text take `ceil(c * n / d)` scaled
/// cells of `PROJECT_SCALE` terminal cells each. Kitty draws a fractional run a little
/// narrower than its cells, so a split shows as a gap: runs are as long as kitty's
/// seven-scaled-cell explicit width allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fraction {
    numerator: usize,
    denominator: usize,
}

/// How many times normal size the largest `projects` prefixes draw at, and so how many
/// terminal rows each sized row takes.
pub(crate) const PROJECT_SCALE: usize = 2;

/// The fractions of [`PROJECT_SCALE`] a `projects` prefix takes, smallest first: 1.2x to
/// 2x normal size.
const PROJECT_SIZES: [Fraction; 5] = [
    Fraction {
        numerator: 3,
        denominator: 5,
    },
    Fraction {
        numerator: 2,
        denominator: 3,
    },
    Fraction {
        numerator: 3,
        denominator: 4,
    },
    Fraction {
        numerator: 5,
        denominator: 6,
    },
    Fraction {
        numerator: 1,
        denominator: 1,
    },
];

/// A project's text size by its task count against the largest listed project's, on a
/// log scale so one huge project does not shrink every other one to the smallest size.
/// The largest projects take the whole scale, and so does every project when none has
/// a task.
pub(crate) fn project_size(total: usize, largest: usize) -> Fraction {
    let last = PROJECT_SIZES.len() - 1;
    if largest == 0 {
        return PROJECT_SIZES[last];
    }
    let along = (total as f64).ln_1p() / (largest as f64).ln_1p();
    PROJECT_SIZES[((along * PROJECT_SIZES.len() as f64) as usize).min(last)]
}

/// A project colour that can carry a hue, or `None` when it is too close to grey.
pub fn heading_color(project: Option<Rgb>) -> Option<Rgb> {
    let min_chroma = crate::recipe::embedded().heading.min_chroma;
    project.filter(|color| color.chroma() >= min_chroma)
}

/// A top-level goal's hue: the project colour turned by the recipe's goal turn for the
/// goal's `ordinal` among the headed goals sharing its parent (a lane, or the roots), in
/// display order, cycling, so neighbours differ. `None` for a near-grey project.
pub fn goal_hue(project: Rgb, ordinal: usize) -> Option<Rgb> {
    let turns = &crate::recipe::embedded().heading.goal_turns;
    heading_color(Some(project))?;
    Some(project.rotate_hue(turns[ordinal % turns.len()]))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    Auto,
    Always,
    Never,
}

impl ColorMode {
    pub fn parse(value: &str) -> Result<ColorMode> {
        match value {
            "auto" => Ok(ColorMode::Auto),
            "always" => Ok(ColorMode::Always),
            "never" => Ok(ColorMode::Never),
            other => Err(Error::Validation(format!(
                "color mode must be auto, always, or never, got {other:?}"
            ))),
        }
    }

    /// An explicit always or never wins. Nonempty `NO_COLOR` suppresses auto
    /// and any configured mode. Validate `TASKS_COLOR` even when overridden.
    pub fn resolve(
        flag: Option<&str>,
        configured: Option<&str>,
        no_color: bool,
    ) -> Result<ColorMode> {
        let flag = flag.map(ColorMode::parse).transpose()?;
        let configured = configured
            .map(|value| {
                ColorMode::parse(value).map_err(|_| {
                    Error::Config(format!(
                        "TASKS_COLOR must be auto, always, or never, got {value:?}"
                    ))
                })
            })
            .transpose()?;
        Ok(match (flag, no_color, configured) {
            (Some(ColorMode::Auto) | None, true, _) => ColorMode::Never,
            (Some(mode), _, _) => mode,
            (None, false, Some(mode)) => mode,
            (None, false, None) => ColorMode::Never,
        })
    }
}

/// Combined task and 1-hop neighborhood activity quantized to `0..=255` (`0` = cold, `255` = hot).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activity(pub u8);

impl Activity {
    pub const COLD: Activity = Activity(0);
    pub const HOT: Activity = Activity(255);

    pub fn from_unit(a: f64) -> Activity {
        Activity((a.clamp(0.0, 1.0) * 255.0).round() as u8)
    }

    pub fn unit(self) -> f64 {
        f64::from(self.0) / f64::from(Self::HOT.0)
    }
}

/// The unit value at three decimals: short on every row, and `from_unit` recovers the step.
impl serde::Serialize for Activity {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_f64((self.unit() * 1000.0).round() / 1000.0)
    }
}

/// A role, never a color. Call sites name what a span means; this module decides how that
/// looks, so the same meaning renders identically in every view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Title {
        color: Rgb,
        activity: Activity,
    },
    Project(Rgb),
    /// A project prefix at its title-scale shade for how recently the project changed:
    /// hot today, cold from the date scale's horizon on. Without a recency and a title
    /// scale, the plain project colour.
    ProjectActivity {
        color: Rgb,
        when: When,
    },
    Identity(Rgb),
    /// A task id: its fixed project shade toward white, independent of title activity.
    Id(Rgb),
    /// A goal id: bold, in its fixed project shade when assigned, else bold alone.
    GoalId(Option<Rgb>),
    /// A tree guide segment painted at its column depth.
    TreeGuide {
        color: Option<Rgb>,
        depth: usize,
    },
    Status(Status),
    Chrome,
    Emphasis,
    Warning,
    Error,
    Urgent,
    Ok,
    /// A date, painted by its distance from today (docs/configuration.md): from its
    /// project's hottest title shade, or cyan without one, toward the faded end.
    Date {
        when: When,
        project: Option<Rgb>,
    },
    /// A priority, painted on the magenta scale when the painter has one
    /// (docs/configuration.md), else bold at P0 and P1.
    Priority(u8),
    /// A section or title, bold and optionally in its project color.
    Heading(Option<Rgb>),
}

/// Which day a date cell shows. `Today` is the due column's `now`, which names no date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Today,
    On(time::Date),
}

const WHITE: Rgb = Rgb {
    r: 255,
    g: 255,
    b: 255,
};

/// The truecolor shade used for task IDs of a project with an identity color.
pub(crate) fn id_color(color: Rgb) -> Rgb {
    color.mix(WHITE, crate::recipe::embedded().id.toward_white)
}

/// How far along the scale a date `age_days` calendar days from today sits: 0 is today,
/// 1 is the recipe's horizon or beyond. Logarithmic with a sub-day offset, so today stands
/// apart from every other day and the scale falls off quickly from there: yesterday
/// already sits a third of the way along and last week past half.
pub fn fade(age_days: u64) -> f64 {
    let date = &crate::recipe::embedded().date;
    let along = |days: f64| (days / date.offset_days).ln_1p();
    (along(age_days as f64) / along(date.horizon_days)).min(1.0)
}

/// Today and the date scale's ends, fixed for one run. The recent end is the date's
/// project title at its hottest, so a date reads as the start of its row's title scale;
/// a date with no project starts from the palette's cyan.
#[derive(Debug, Clone, Copy)]
pub struct Recency {
    today: time::Date,
    titles: TitleScale,
    cyan: Rgb,
    old: Rgb,
}

impl Recency {
    pub fn new(today: time::Date, palette: &Palette) -> Recency {
        Recency {
            today,
            titles: TitleScale::new(palette),
            cyan: palette.cyan,
            old: palette.old(),
        }
    }

    /// The color for `when`, by its absolute distance from today.
    pub fn color(&self, when: When, project: Option<Rgb>) -> Rgb {
        let day = match when {
            When::Today => self.today,
            When::On(day) => day,
        };
        let age = (self.today - day).whole_days().unsigned_abs();
        let recent = match project {
            Some(color) => self.titles.color(color, Activity::HOT),
            None => self.cyan,
        };
        recent.mix(self.old, fade(age))
    }

    /// How warm `when` is: hot today, cold from the date scale's horizon on.
    pub fn warmth(&self, when: When) -> Activity {
        let day = match when {
            When::Today => self.today,
            When::On(day) => day,
        };
        Activity::from_unit(1.0 - fade((self.today - day).whole_days().unsigned_abs()))
    }
}

/// The five priority colors, fixed for one run. The recipe places P0 to P4 in even steps
/// from magenta toward the scale's end, P0 and P1 sharing a color with bold setting P0
/// apart. The end is dimmer than the date scale's old end: magenta and that end are close
/// in lightness, which left P1 to P3 hard to tell apart.
#[derive(Debug, Clone, Copy)]
pub struct PriorityScale {
    steps: [Rgb; 5],
}

impl PriorityScale {
    pub fn new(magenta: Rgb, palette: &Palette) -> PriorityScale {
        let recipe = &crate::recipe::embedded().priority;
        let end = palette.fg.mix(palette.bg, recipe.toward_background);
        PriorityScale {
            steps: recipe.steps.map(|t| magenta.mix(end, t)),
        }
    }

    /// `priority` is validated 0-4 wherever a record is read.
    pub fn color(&self, priority: u8) -> Rgb {
        self.steps[usize::from(priority)]
    }
}

/// Shared OKLab lightness range, directed toward readable ink on the run's background,
/// with the recipe's cold lightness, span and contrast floor.
#[derive(Debug, Clone, Copy)]
pub struct TitleScale {
    bg: Rgb,
    ink_lightness: f64,
    cold_lightness: f64,
    lightness_span: f64,
    min_contrast: f64,
}

impl TitleScale {
    pub fn new(palette: &Palette) -> TitleScale {
        let black = Rgb { r: 0, g: 0, b: 0 };
        let recipe = &crate::recipe::embedded().title;
        TitleScale {
            bg: palette.bg,
            cold_lightness: recipe.cold_lightness,
            lightness_span: recipe.lightness_span,
            min_contrast: recipe.min_contrast,
            ink_lightness: if WHITE.contrast_ratio(palette.bg) >= black.contrast_ratio(palette.bg) {
                1.0
            } else {
                0.0
            },
        }
    }

    /// Retain a quantized color that passes contrast while approaching from the target.
    fn readable(&self, base: Rgb, lightness: f64) -> (f64, Rgb) {
        let color = base.with_lightness(lightness);
        if color.contrast_ratio(self.bg) >= self.min_contrast {
            return (lightness, color);
        }
        let (mut failed, mut passed) = (lightness, self.ink_lightness);
        let mut color = base.with_lightness(passed);
        for _ in 0..20 {
            let mid = 0.5 * (failed + passed);
            let candidate = base.with_lightness(mid);
            if candidate.contrast_ratio(self.bg) >= self.min_contrast {
                passed = mid;
                color = candidate;
            } else {
                failed = mid;
            }
        }
        (passed, color)
    }

    pub fn color(&self, base: Rgb, activity: Activity) -> Rgb {
        let (cold, _) = self.readable(base, self.cold_lightness);
        let hot = if self.ink_lightness == 1.0 {
            (cold + self.lightness_span).min(1.0)
        } else {
            (cold - self.lightness_span).max(0.0)
        };
        self.readable(base, cold + (hot - cold) * activity.unit()).1
    }
}

const BLACK: Rgb = Rgb { r: 0, g: 0, b: 0 };

/// Depth-progressive OKLab connector scale with a quantized contrast floor against `bg`,
/// on the recipe's tree parameters.
#[derive(Debug, Clone, Copy)]
pub struct TreeScale {
    bg: Rgb,
    target: Rgb,
    bw_ink: Rgb,
    recipe: &'static crate::recipe::TreeRecipe,
}

impl TreeScale {
    pub fn new(palette: &Palette) -> Self {
        let recipe = &crate::recipe::embedded().tree;
        let bw_ink = if WHITE.contrast_ratio(palette.bg) >= BLACK.contrast_ratio(palette.bg) {
            WHITE
        } else {
            BLACK
        };
        let target = if palette.fg.contrast_ratio(palette.bg) >= recipe.min_contrast {
            palette.fg
        } else {
            bw_ink
        };
        TreeScale {
            bg: palette.bg,
            target,
            bw_ink,
            recipe,
        }
    }

    fn repair(&self, sampled: Rgb) -> Rgb {
        let floor = self.recipe.min_contrast;
        if sampled.contrast_ratio(self.bg) >= floor {
            return sampled;
        }
        let (mut failed, mut passed) = (0.0_f64, 1.0_f64);
        let mut result = self.bw_ink;
        debug_assert!(result.contrast_ratio(self.bg) >= floor);
        for _ in 0..20 {
            let mid = 0.5 * (failed + passed);
            let candidate = sampled.mix(self.bw_ink, mid);
            if candidate.contrast_ratio(self.bg) >= floor {
                passed = mid;
                result = candidate;
            } else {
                failed = mid;
            }
        }
        result
    }

    pub fn color(&self, project: Option<Rgb>, depth: usize) -> Rgb {
        let cap = self.recipe.depth_cap;
        let step = (depth.clamp(1, cap) - 1) as f64 / (cap - 1) as f64;
        let start = match project {
            Some(color) => id_color(color),
            None => self.target,
        }
        .mix(self.bg, self.recipe.start_mute);
        self.repair(start.mix(self.target, step))
    }
}

/// Paints for one output stream. `main` builds one per stream, because stdout and stderr
/// are redirected independently and only `Auto` can differ between them.
pub struct Painter {
    enabled: bool,
    recency: Option<Recency>,
    priority: Option<PriorityScale>,
    title: Option<TitleScale>,
    tree: Option<TreeScale>,
    sizing: bool,
}

impl Painter {
    pub fn new(mode: ColorMode, format: Format, stream_is_terminal: bool) -> Painter {
        Painter {
            enabled: format == Format::Pretty
                && match mode {
                    ColorMode::Auto => stream_is_terminal,
                    ColorMode::Always => true,
                    ColorMode::Never => false,
                },
            recency: None,
            priority: None,
            title: None,
            tree: None,
            sizing: false,
        }
    }

    /// Headings scale with kitty text sizing (OSC 66) only when `on`; `main` decides it
    /// with [`text_sizing_on`].
    pub fn with_text_sizing(self, on: bool) -> Painter {
        Painter { sizing: on, ..self }
    }

    /// Scale complete words so glyph rounding at a block boundary cannot split a word.
    /// A heading with a word too wide for one block uses normal-sized bold text.
    pub(crate) fn scaled_heading(
        &self,
        text: &str,
        role: Role,
        available: Option<usize>,
    ) -> Option<String> {
        use std::fmt::Write as _;

        if !self.sizing {
            return None;
        }
        let scale = role.scale();
        let width = scale.line_width(text)?;
        let clipped;
        let text = if let Some(available) = available.filter(|&available| width > available) {
            // Scaling never takes fewer cells than plain text. Start at the plain
            // width limit and trim until the encoded blocks plus ellipsis fit.
            use crate::ellipsis::{Measure, clip};
            let limit = clip(text, available, Measure::DisplayCells);
            let limit = limit.strip_suffix('…').unwrap_or(&limit);
            clipped = limit
                .char_indices()
                .map(|(end, _)| end)
                .chain(std::iter::once(limit.len()))
                .rev()
                .map(|end| format!("{}…", limit[..end].trim_end_matches(' ')))
                .find(|candidate| {
                    scale
                        .line_width(candidate)
                        .is_some_and(|width| width <= available)
                })?;
            &clipped
        } else {
            text
        };
        let mut scaled = String::new();
        for piece in text.split_inclusive(' ') {
            let (word, spaces) = heading_word(piece);
            let width = scale.word_width(word);
            if width == 0 {
                scaled.push_str(word);
            } else {
                write!(
                    scaled,
                    "\x1b]66;s=2:n={}:d={}:w={width}:v=2;{word}\x07",
                    scale.numerator, scale.denominator
                )
                .expect("writing to String");
            }
            scaled.push_str(spaces);
        }
        (!scaled.is_empty()).then_some(scaled)
    }

    /// Whether this painter draws kitty text sizing.
    pub(crate) fn sizes_text(&self) -> bool {
        self.sizing
    }

    /// `text` drawn at `size` of [`PROJECT_SCALE`] with kitty text sizing: one run at the
    /// whole scale, else bottom-aligned in its block, so its baseline meets a normal-size
    /// row drawn on the block's last row, in as few runs as kitty's
    /// seven-scaled-cell explicit width allows; plain `text` without a size or with
    /// sizing off.
    pub(crate) fn sized(&self, text: &str, size: Option<Fraction>) -> String {
        use std::fmt::Write as _;

        let Some(shrink) = size.filter(|_| self.sizing) else {
            return text.into();
        };
        if shrink.numerator == shrink.denominator {
            // Whole cells: kitty sizes each character itself, so no width limits the run
            // and nothing splits it.
            return format!("\x1b]66;s={PROJECT_SCALE};{text}\x07");
        }
        let mut sized = String::new();
        let mut run = String::new();
        let mut cells = 0;
        let mut flush = |run: &mut String, cells: &mut usize| {
            if !run.is_empty() {
                let width = (*cells * shrink.numerator).div_ceil(shrink.denominator);
                write!(
                    sized,
                    "\x1b]66;s={PROJECT_SCALE}:n={}:d={}:w={width}:v=1;{run}\x07",
                    shrink.numerator, shrink.denominator
                )
                .expect("writing to String");
                run.clear();
                *cells = 0;
            }
        };
        for c in text.chars() {
            let width = crate::ellipsis::display_cells(c.encode_utf8(&mut [0; 4]));
            if (cells + width) * shrink.numerator > 7 * shrink.denominator {
                flush(&mut run, &mut cells);
            }
            run.push(c);
            cells += width;
        }
        flush(&mut run, &mut cells);
        sized
    }

    /// Dates paint only with a recency; without one `Style::Date` is the identity.
    pub fn with_recency(self, recency: Recency) -> Painter {
        Painter {
            recency: Some(recency),
            ..self
        }
    }

    /// Priorities paint on the scale only with one; without it P0 and P1 are bold.
    pub fn with_priority_scale(self, scale: PriorityScale) -> Painter {
        Painter {
            priority: Some(scale),
            ..self
        }
    }

    /// Titles modulate by activity only with a `TitleScale`; without one they use their
    /// unmodulated project color.
    pub fn with_title_scale(self, scale: TitleScale) -> Painter {
        Painter {
            title: Some(scale),
            ..self
        }
    }

    pub fn with_tree_scale(self, scale: TreeScale) -> Painter {
        Painter {
            tree: Some(scale),
            ..self
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Wraps `text` without changing its visible width, so callers pad first and paint
    /// last. `text` must not contain a newline: the reset has to land before any break.
    pub fn paint(&self, style: Style, text: &str) -> String {
        debug_assert!(
            !text.contains('\n'),
            "paint spans a newline; the reset would land after the break: {text:?}"
        );
        let code: String = match style {
            Style::Title { color, activity } => {
                let shade = match &self.title {
                    Some(scale) => scale.color(color, activity),
                    None => color,
                };
                format!("38;2;{};{};{}", shade.r, shade.g, shade.b)
            }
            Style::Project(color) | Style::Identity(color) => {
                format!("38;2;{};{};{}", color.r, color.g, color.b)
            }
            Style::ProjectActivity { color, when } => {
                let shade = match (&self.recency, &self.title) {
                    (Some(recency), Some(scale)) => scale.color(color, recency.warmth(when)),
                    _ => color,
                };
                format!("38;2;{};{};{}", shade.r, shade.g, shade.b)
            }
            Style::Id(color) => {
                let shade = id_color(color);
                format!("38;2;{};{};{}", shade.r, shade.g, shade.b)
            }
            Style::GoalId(Some(color)) => {
                let shade = id_color(color);
                format!("1;38;2;{};{};{}", shade.r, shade.g, shade.b)
            }
            Style::GoalId(None) => "1".into(),
            Style::TreeGuide { color, depth } => match &self.tree {
                Some(scale) => {
                    let shade = scale.color(color, depth);
                    format!("38;2;{};{};{}", shade.r, shade.g, shade.b)
                }
                None => "2".into(),
            },
            Style::Date { when, project } => match &self.recency {
                Some(recency) => {
                    let color = recency.color(when, project);
                    format!("38;2;{};{};{}", color.r, color.g, color.b)
                }
                None => return text.into(),
            },
            Style::Priority(priority) => match &self.priority {
                Some(scale) => {
                    let color = scale.color(priority);
                    let bold = if priority == 0 { "1;" } else { "" };
                    format!("{bold}38;2;{};{};{}", color.r, color.g, color.b)
                }
                None if priority <= 1 => "1".into(),
                None => return text.into(),
            },
            Style::Heading(None) => "1".into(),
            Style::Heading(Some(color)) => format!("1;38;2;{};{};{}", color.r, color.g, color.b),
            Style::Status(Status::Idea) => "34".into(),
            Style::Status(Status::Todo) => return text.into(),
            Style::Status(Status::Doing) => "33".into(),
            Style::Status(Status::Blocked) => "31".into(),
            Style::Status(Status::Shelved) => "2;34".into(),
            Style::Status(Status::Done) => "2;32".into(),
            Style::Status(Status::Dropped | Status::Moved) => "2;31".into(),
            Style::Chrome => "2".into(),
            Style::Emphasis => "1".into(),
            Style::Warning => "33".into(),
            Style::Error => "31".into(),
            Style::Urgent => "1;31".into(),
            Style::Ok => "32".into(),
        };
        if self.enabled {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_precedence_and_validates_config_even_when_overridden() {
        assert_eq!(
            ColorMode::resolve(None, None, false).unwrap(),
            ColorMode::Never
        );
        assert_eq!(
            ColorMode::resolve(None, Some("auto"), false).unwrap(),
            ColorMode::Auto
        );
        assert_eq!(
            ColorMode::resolve(None, Some("always"), true).unwrap(),
            ColorMode::Never
        );
        assert_eq!(
            ColorMode::resolve(Some("always"), Some("never"), true).unwrap(),
            ColorMode::Always
        );
        assert_eq!(
            ColorMode::resolve(Some("auto"), Some("always"), true).unwrap(),
            ColorMode::Never
        );
        assert_eq!(
            ColorMode::resolve(Some("auto"), Some("never"), false).unwrap(),
            ColorMode::Auto
        );
        assert_eq!(
            ColorMode::resolve(Some("never"), Some("always"), false).unwrap(),
            ColorMode::Never
        );
        assert_eq!(
            ColorMode::resolve(Some("chartreuse"), None, false)
                .unwrap_err()
                .kind(),
            "validation"
        );
        assert_eq!(
            ColorMode::resolve(Some("never"), Some("chartreuse"), false)
                .unwrap_err()
                .kind(),
            "config"
        );
    }

    #[test]
    fn painter_obeys_format_mode_stream_and_roles() {
        let plain = Painter::new(ColorMode::Always, Format::Json, true);
        assert_eq!(plain.paint(Style::Error, "error"), "error");

        let redirected = Painter::new(ColorMode::Auto, Format::Pretty, false);
        assert_eq!(redirected.paint(Style::Heading(None), "heading"), "heading");

        let terminal = Painter::new(ColorMode::Auto, Format::Pretty, true);
        assert_eq!(
            terminal.paint(Style::Heading(None), "heading"),
            "\x1b[1mheading\x1b[0m"
        );

        let colored = Painter::new(ColorMode::Always, Format::Pretty, false);
        for (style, code) in [
            (Style::Status(Status::Idea), "34"),
            (Style::Status(Status::Doing), "33"),
            (Style::Status(Status::Blocked), "31"),
            (Style::Status(Status::Shelved), "2;34"),
            (Style::Status(Status::Done), "2;32"),
            (Style::Status(Status::Dropped), "2;31"),
            (Style::Status(Status::Moved), "2;31"),
            (Style::Chrome, "2"),
            (Style::Emphasis, "1"),
            (Style::Warning, "33"),
            (Style::Error, "31"),
            (Style::Urgent, "1;31"),
            (Style::Ok, "32"),
            (Style::Heading(None), "1"),
        ] {
            let painted = colored.paint(style, "x");
            assert_eq!(painted, format!("\x1b[{code}mx\x1b[0m"));
            assert!(painted.ends_with("\x1b[0m"));
        }
        assert_eq!(
            colored.paint(Style::Heading(Some(Rgb { r: 1, g: 2, b: 3 })), "x"),
            "\x1b[1;38;2;1;2;3mx\x1b[0m"
        );
        assert_eq!(colored.paint(Style::Status(Status::Todo), "todo"), "todo");
    }

    #[test]
    fn the_id_role_paints_its_project_colour_lightened_toward_white() {
        let colored = Painter::new(ColorMode::Always, Format::Pretty, false);
        let hex = |value| Rgb::parse_hex(value).unwrap();
        // each colour mixed 30% of the way to white in OKLab, computed outside tasks
        for (base, shade) in [("#123456", "#546c87"), ("#abcdef", "#c4dcf4")] {
            let (base, shade) = (hex(base), hex(shade));
            assert_eq!(
                colored.paint(Style::Id(base), "x"),
                format!("\x1b[38;2;{};{};{}mx\x1b[0m", shade.r, shade.g, shade.b)
            );
            assert!(
                shade.lightness() > base.lightness(),
                "{base:?} -> {shade:?}"
            );
        }
        // white has nowhere lighter to go
        assert_eq!(
            colored.paint(Style::Id(hex("#ffffff")), "x"),
            "\x1b[38;2;255;255;255mx\x1b[0m"
        );
        let plain = Painter::new(ColorMode::Never, Format::Pretty, true);
        assert_eq!(plain.paint(Style::Id(hex("#123456")), "x"), "x");
    }

    use crate::palette::{Palette, Rgb};
    use ::time::{Date, Month};

    fn day(y: i32, m: Month, d: u8) -> Date {
        Date::from_calendar_date(y, m, d).unwrap()
    }

    fn palette() -> Palette {
        Palette::parse("fg=#e5e3d7 bg=#13140d cyan=#00d7ff").unwrap()
    }

    #[test]
    fn fade_is_steep_near_today_and_clipped_at_six_months() {
        for (age, expected) in [
            (0, 0.0),
            (1, 0.320),
            (2, 0.406),
            (7, 0.569),
            (28, 0.752),
            (91, 0.909),
            (180, 1.0),
            (5000, 1.0),
        ] {
            assert!(
                (fade(age) - expected).abs() < 0.001,
                "age {age}: {}",
                fade(age)
            );
        }
    }

    #[test]
    fn recency_runs_from_cyan_to_a_dimmed_foreground_by_absolute_distance() {
        let today = day(2026, Month::September, 25);
        let recency = Recency::new(today, &palette());
        let cyan = Rgb {
            r: 0,
            g: 0xd7,
            b: 0xff,
        };
        let old = Rgb {
            r: 125,
            g: 125,
            b: 115,
        };
        assert_eq!(recency.color(When::Today, None), cyan);
        assert_eq!(recency.color(When::On(today), None), cyan);
        assert_eq!(
            recency.color(When::On(day(2023, Month::January, 1)), None),
            old
        );
        let past = recency.color(When::On(day(2026, Month::September, 15)), None);
        let future = recency.color(When::On(day(2026, Month::October, 5)), None);
        assert_eq!(past, future, "ten days either side is the same distance");
        assert_ne!(past, cyan);
        assert_ne!(past, old);
    }

    #[test]
    fn a_dated_project_starts_from_its_hottest_title_shade() {
        let today = day(2026, Month::September, 25);
        let palette = palette();
        let recency = Recency::new(today, &palette);
        let teal = Rgb {
            r: 0x2a,
            g: 0x9d,
            b: 0x8f,
        };
        let hottest = TitleScale::new(&palette).color(teal, Activity::HOT);
        assert_eq!(recency.color(When::Today, Some(teal)), hottest);
        assert_eq!(
            recency.color(When::On(day(2023, Month::January, 1)), Some(teal)),
            palette.old(),
            "every project fades to the same end"
        );
        let yesterday = recency.color(When::On(day(2026, Month::September, 24)), Some(teal));
        assert_eq!(yesterday, hottest.mix(palette.old(), fade(1)));
    }

    fn magenta() -> Rgb {
        Rgb {
            r: 0xd7,
            g: 0x5f,
            b: 0xd7,
        }
    }

    #[test]
    fn the_priority_scale_samples_the_mix_at_fixed_steps() {
        let palette = palette();
        let scale = PriorityScale::new(magenta(), &palette);
        // Its own end, dimmer than the date scale's, so the steps sit apart.
        let end = palette.fg.mix(palette.bg, 0.75);
        assert_eq!(scale.color(0), magenta());
        assert_eq!(scale.color(1), magenta());
        assert_eq!(scale.color(2), magenta().mix(end, 1.0 / 3.0));
        assert_eq!(scale.color(3), magenta().mix(end, 2.0 / 3.0));
        assert_eq!(scale.color(4), end);
        // The reference values the end-to-end tests pin.
        assert_eq!(
            scale.color(2),
            Rgb {
                r: 163,
                g: 88,
                b: 159
            }
        );
        assert_eq!(
            scale.color(3),
            Rgb {
                r: 112,
                g: 78,
                b: 106
            }
        );
    }

    #[test]
    fn with_this_fixture_the_steps_fall_in_lightness() {
        // A fixture property, not a guarantee: a theme whose magenta equals the old end
        // collapses the scale (docs/task-model.md).
        let scale = PriorityScale::new(magenta(), &palette());
        let lightness: Vec<f64> = (1..=4).map(|p| scale.color(p).lightness()).collect();
        assert!(
            lightness.windows(2).all(|pair| pair[0] > pair[1]),
            "{lightness:?}"
        );
    }

    #[test]
    fn the_priority_role_paints_the_scale_or_falls_back_to_bold() {
        let bare = Painter::new(ColorMode::Always, Format::Pretty, false);
        assert_eq!(bare.paint(Style::Priority(0), "P0"), "\x1b[1mP0\x1b[0m");
        assert_eq!(bare.paint(Style::Priority(1), "P1"), "\x1b[1mP1\x1b[0m");
        for p in 2..=4 {
            assert_eq!(bare.paint(Style::Priority(p), "Px"), "Px");
        }

        let scaled = Painter::new(ColorMode::Always, Format::Pretty, false)
            .with_priority_scale(PriorityScale::new(magenta(), &palette()));
        assert_eq!(
            scaled.paint(Style::Priority(0), "P0"),
            "\x1b[1;38;2;215;95;215mP0\x1b[0m"
        );
        assert_eq!(
            scaled.paint(Style::Priority(1), "P1"),
            "\x1b[38;2;215;95;215mP1\x1b[0m"
        );
        assert_eq!(
            scaled.paint(Style::Priority(4), "P4"),
            "\x1b[38;2;64;64;56mP4\x1b[0m"
        );

        let off = Painter::new(ColorMode::Never, Format::Pretty, true)
            .with_priority_scale(PriorityScale::new(magenta(), &palette()));
        assert_eq!(off.paint(Style::Priority(0), "P0"), "P0");
    }

    #[test]
    fn the_date_role_paints_truecolor_only_with_a_recency() {
        let today = day(2026, Month::September, 25);
        let bare = Painter::new(ColorMode::Always, Format::Pretty, false);
        assert_eq!(
            bare.paint(
                Style::Date {
                    when: When::Today,
                    project: None
                },
                "2026-09-25"
            ),
            "2026-09-25"
        );
        let dated = bare.with_recency(Recency::new(today, &palette()));
        assert_eq!(
            dated.paint(
                Style::Date {
                    when: When::Today,
                    project: None
                },
                "2026-09-25"
            ),
            "\x1b[38;2;0;215;255m2026-09-25\x1b[0m"
        );
        let off = Painter::new(ColorMode::Never, Format::Pretty, true)
            .with_recency(Recency::new(today, &palette()));
        assert_eq!(
            off.paint(
                Style::Date {
                    when: When::Today,
                    project: None
                },
                "2026-09-25"
            ),
            "2026-09-25"
        );
        assert!(dated.enabled());
        assert!(!off.enabled());
    }
    #[test]
    fn activity_serializes_to_three_decimals_that_recover_every_step() {
        for step in 0..=u8::MAX {
            let json = serde_json::to_string(&Activity(step)).unwrap();
            assert!(json.len() <= "0.749".len(), "{step}: {json}");
            let unit: f64 = json.parse().unwrap();
            assert_eq!(Activity::from_unit(unit), Activity(step), "{json}");
        }
        assert_eq!(serde_json::to_string(&Activity::COLD).unwrap(), "0.0");
        assert_eq!(serde_json::to_string(&Activity::HOT).unwrap(), "1.0");
    }

    #[test]
    fn activity_title_scale_covers_palette_edges() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/activity-title-mapping.json"
        ))
        .unwrap();
        let black = Rgb::parse_hex("#000000").unwrap();
        let white = Rgb::parse_hex("#ffffff").unwrap();
        for bg in fixture["backgrounds"].as_array().unwrap() {
            let bg = Rgb::parse_hex(bg.as_str().unwrap()).unwrap();
            let palette = Palette {
                bg,
                ..Palette::builtin()
            };
            let scale = TitleScale::new(&palette);
            let direction = if white.contrast_ratio(bg) >= black.contrast_ratio(bg) {
                1.0
            } else {
                -1.0
            };
            for hex in fixture["colors"].as_array().unwrap() {
                let base = Rgb::parse_hex(hex.as_str().unwrap()).unwrap();
                let cold = scale.color(base, Activity::COLD);
                let hot = scale.color(base, Activity::HOT);
                assert!(
                    (hot.lightness() - cold.lightness()) * direction >= 0.20,
                    "{hex} on {bg:?}"
                );
                let mut previous = cold.lightness();
                for a in 0..=255 {
                    let color = scale.color(base, Activity(a));
                    assert!(
                        color.contrast_ratio(bg) >= 3.5,
                        "{hex} at {a} on {bg:?}: {color:?}"
                    );
                    let lightness = color.lightness();
                    assert!(
                        (lightness - previous) * direction >= -0.002,
                        "{hex} at {a} on {bg:?}"
                    );
                    previous = lightness;
                }
                if bg == Palette::builtin().bg {
                    assert!((cold.lightness() - 0.60).abs() <= 0.003, "{hex}");
                    assert!((hot.lightness() - 0.90).abs() <= 0.003, "{hex}");
                }
            }
        }
    }

    #[test]
    fn activity_title_scale_matches_captured_goals() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/activity-title-mapping.json"
        ))
        .unwrap();
        let scale = TitleScale::new(&Palette::builtin());
        let rows = fixture["goals"].as_array().unwrap();
        assert_eq!(rows.len(), 80);
        let mut projects: std::collections::BTreeMap<&str, Vec<f64>> =
            std::collections::BTreeMap::new();
        for row in rows {
            let base = Rgb::parse_hex(row["base"].as_str().unwrap()).unwrap();
            let actual = scale.color(
                base,
                Activity(row["activity"].as_u64().unwrap().try_into().unwrap()),
            );
            let expected = Rgb::parse_hex(row["expected"].as_str().unwrap()).unwrap();
            for (got, want) in [actual.r, actual.g, actual.b]
                .into_iter()
                .zip([expected.r, expected.g, expected.b])
            {
                assert!(got.abs_diff(want) <= 1, "{row}: {actual:?}");
            }
            projects
                .entry(row["project"].as_str().unwrap())
                .or_default()
                .push(actual.lightness());
        }
        assert_eq!(projects.len(), 19);
        for (project, expected_span) in [
            ("ops", 0.2993),
            ("sci", 0.2003),
            ("material", 0.0482),
            ("mind6", 0.2844),
        ] {
            let values = &projects[project];
            let low = values.iter().copied().fold(f64::INFINITY, f64::min);
            let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            assert!(
                (high - low - expected_span).abs() <= 0.006,
                "{project}: {}",
                high - low
            );
        }
    }

    #[test]
    fn painter_modulates_title_only_when_title_scale_is_present() {
        let base = Rgb::parse_hex("#abcdef").unwrap();
        let plain_painter = Painter::new(ColorMode::Always, Format::Pretty, true);
        assert_eq!(
            plain_painter.paint(
                Style::Title {
                    color: base,
                    activity: Activity::COLD
                },
                "Title"
            ),
            "\x1b[38;2;171;205;239mTitle\x1b[0m"
        );

        let scaled_painter = plain_painter.with_title_scale(TitleScale::new(&Palette::builtin()));
        assert_eq!(
            scaled_painter.paint(
                Style::Title {
                    color: base,
                    activity: Activity::HOT
                },
                "Title"
            ),
            "\x1b[38;2;197;226;255mTitle\x1b[0m"
        );
        let cold_painted = scaled_painter.paint(
            Style::Title {
                color: base,
                activity: Activity::COLD,
            },
            "Title",
        );
        assert_ne!(cold_painted, "\x1b[38;2;171;205;239mTitle\x1b[0m");
    }

    #[test]
    fn tree_guide_contrast_and_unassigned_depth() {
        let dark = Palette::parse("fg=#e5e3d7 bg=#13140d cyan=#00d7ff").unwrap();
        let light = Palette::parse("fg=#1e1e1e bg=#ffffff cyan=#005f87").unwrap();
        let arbitrary = Palette::parse("fg=#dbe7f0 bg=#223344 cyan=#00d7ff").unwrap();
        let low_fg = Palette::parse("fg=#283848 bg=#223344 cyan=#00d7ff").unwrap();
        let project = Rgb::parse_hex("#4e9af1").unwrap();

        for pal in [&dark, &light, &arbitrary, &low_fg] {
            let scale = TreeScale::new(pal);
            for proj in [None, Some(project)] {
                for depth in 1..=8 {
                    let c = scale.color(proj, depth);
                    assert!(
                        c.contrast_ratio(pal.bg) >= 3.0,
                        "contrast {} < 3.0 on bg {:?} proj {:?} depth {depth}",
                        c.contrast_ratio(pal.bg),
                        pal.bg,
                        proj
                    );
                }
            }
        }

        let dark_scale = TreeScale::new(&dark);
        assert_ne!(dark_scale.color(None, 1), dark_scale.color(None, 6));
        let light_scale = TreeScale::new(&light);
        assert_ne!(light_scale.color(None, 1), light_scale.color(None, 6));
    }

    #[test]
    fn tree_guide_column_depth_is_stable() {
        let dark = Palette::parse("fg=#e5e3d7 bg=#13140d cyan=#00d7ff").unwrap();
        let scale = TreeScale::new(&dark);
        let proj = Some(Rgb::parse_hex("#e07a5f").unwrap());

        assert_eq!(scale.color(proj, 0), scale.color(proj, 1));
        assert_ne!(scale.color(proj, 1), scale.color(proj, 2));
        assert_ne!(scale.color(proj, 2), scale.color(proj, 6));
        // Saturation at depth 6
        assert_eq!(scale.color(proj, 6), scale.color(proj, 7));
        assert_eq!(scale.color(proj, 6), scale.color(proj, 12));
        assert_eq!(scale.color(None, 6), scale.color(None, 10));
    }

    #[test]
    fn tree_guide_disabled_and_no_palette() {
        let rgb = Rgb::parse_hex("#123456").unwrap();
        let no_palette = Painter::new(ColorMode::Always, Format::Pretty, false);
        assert_eq!(
            no_palette.paint(
                Style::TreeGuide {
                    color: Some(rgb),
                    depth: 1
                },
                "├─ "
            ),
            "\x1b[2m├─ \x1b[0m"
        );
        assert_eq!(
            no_palette.paint(Style::GoalId(None), "aa-000001"),
            "\x1b[1maa-000001\x1b[0m"
        );
        assert_eq!(
            no_palette.paint(Style::GoalId(Some(rgb)), "aa-000001"),
            "\x1b[1;38;2;84;108;135maa-000001\x1b[0m"
        );

        let disabled = Painter::new(ColorMode::Never, Format::Pretty, false)
            .with_tree_scale(TreeScale::new(&Palette::builtin()));
        assert_eq!(
            disabled.paint(
                Style::TreeGuide {
                    color: Some(rgb),
                    depth: 2
                },
                "│  "
            ),
            "│  "
        );
        assert_eq!(
            disabled.paint(Style::GoalId(Some(rgb)), "aa-000001"),
            "aa-000001"
        );
        assert_eq!(
            disabled.paint(Style::GoalId(None), "aa-000001"),
            "aa-000001"
        );
    }

    #[test]
    fn tree_guide_saturated_hues_near_fg_floor() {
        let light_floor = Palette::parse("fg=#949494 bg=#ffffff cyan=#005f87").unwrap();
        let dark_floor = Palette::parse("fg=#5a5a5a bg=#000000 cyan=#00d7ff").unwrap();
        assert!(light_floor.fg.contrast_ratio(light_floor.bg) >= 3.0);
        assert!(dark_floor.fg.contrast_ratio(dark_floor.bg) >= 3.0);

        let hues = [
            None,
            Some(Rgb::parse_hex("#00ff00").unwrap()),
            Some(Rgb::parse_hex("#00ffff").unwrap()),
            Some(Rgb::parse_hex("#ffff00").unwrap()),
        ];

        for pal in [&light_floor, &dark_floor] {
            let scale = TreeScale::new(pal);
            for hue in hues {
                for depth in [1, 2, 3, 4, 5, 6, 9] {
                    let emitted = scale.color(hue, depth);
                    assert!(
                        emitted.contrast_ratio(pal.bg) >= 3.0,
                        "hue={hue:?} depth={depth} bg={:?} emitted={emitted:?} ratio={}",
                        pal.bg,
                        emitted.contrast_ratio(pal.bg)
                    );
                }
            }
        }
    }

    fn sizing(
        mode: TextSizing,
        color: ColorMode,
        terminal: bool,
        term: Option<&str>,
        tmux: bool,
    ) -> bool {
        let painter = Painter::new(color, Format::Pretty, terminal);
        text_sizing_on(
            mode,
            Format::Pretty,
            color,
            terminal,
            painter.enabled(),
            term,
            tmux,
        )
    }

    #[test]
    fn text_sizing_rejects_unknown_value() {
        assert_eq!(TextSizing::parse("auto").unwrap(), TextSizing::Auto);
        assert_eq!(TextSizing::parse("always").unwrap(), TextSizing::Always);
        assert_eq!(TextSizing::parse("never").unwrap(), TextSizing::Never);
        assert!(TextSizing::parse("big").is_err());
    }

    #[test]
    fn auto_mode_off_when_not_terminal() {
        let kitty = Some("xterm-kitty");
        assert!(sizing(
            TextSizing::Auto,
            ColorMode::Auto,
            true,
            kitty,
            false
        ));
        assert!(!sizing(
            TextSizing::Auto,
            ColorMode::Auto,
            false,
            kitty,
            false
        ));
        assert!(!sizing(
            TextSizing::Auto,
            ColorMode::Always,
            false,
            kitty,
            false
        ));
        assert!(!sizing(
            TextSizing::Auto,
            ColorMode::Auto,
            true,
            Some("xterm-256color"),
            false
        ));
        assert!(!sizing(
            TextSizing::Auto,
            ColorMode::Auto,
            true,
            None,
            false
        ));
        assert!(!sizing(
            TextSizing::Never,
            ColorMode::Auto,
            true,
            kitty,
            false
        ));
    }

    #[test]
    fn auto_mode_off_under_tmux() {
        assert!(!sizing(
            TextSizing::Auto,
            ColorMode::Auto,
            true,
            Some("xterm-kitty"),
            true
        ));
    }

    #[test]
    fn always_mode_emits_when_piped() {
        assert!(sizing(
            TextSizing::Always,
            ColorMode::Auto,
            false,
            None,
            true
        ));
        let painter = Painter::new(ColorMode::Auto, Format::Pretty, false).with_text_sizing(true);
        assert!(painter.sizing);
        assert!(
            painter
                .scaled_heading("Tag", Role::GoalHeading, None)
                .unwrap()
                .starts_with("\x1b]66;")
        );
        assert!(!text_sizing_on(
            TextSizing::Always,
            Format::Json,
            ColorMode::Always,
            true,
            false,
            None,
            false
        ));
    }

    #[test]
    fn never_with_color_never() {
        assert!(!sizing(
            TextSizing::Always,
            ColorMode::Never,
            true,
            Some("xterm-kitty"),
            false
        ));
        let off = Painter::new(ColorMode::Never, Format::Pretty, true);
        assert!(!off.sizing);
        assert_eq!(
            off.scaled_heading("Tag semantics", Role::LaneHeading, None),
            None
        );
    }

    #[test]
    fn scaled_heading_preserves_whole_words() {
        let painter = Painter::new(ColorMode::Always, Format::Pretty, true).with_text_sizing(true);
        for (role, words) in [
            (Role::GoalHeading, ["Combining", "association", "p-values"]),
            (Role::LaneHeading, ["Research", "planning", "work"]),
        ] {
            let heading = painter
                .scaled_heading(&words.join(" "), role, None)
                .unwrap();
            for word in words {
                assert!(heading.contains(word), "{heading:?} split {word:?}");
            }
        }
    }

    #[test]
    fn scaled_heading_preserves_wide_words_and_spaces() {
        let painter = Painter::new(ColorMode::Always, Format::Pretty, true).with_text_sizing(true);
        let title = "漢字語  p-values";
        assert_eq!(
            painter
                .scaled_heading(title, Role::GoalHeading, None)
                .unwrap(),
            "\x1b]66;s=2:n=5:d=8:w=4:v=2;漢字語\x07  \x1b]66;s=2:n=5:d=8:w=5:v=2;p-values\x07"
        );
        assert_eq!(
            painter.scaled_heading("Characteristically", Role::GoalHeading, None),
            None
        );
    }

    #[test]
    fn scaled_heading_clips_to_its_encoded_width() {
        let painter = Painter::new(ColorMode::Always, Format::Pretty, true).with_text_sizing(true);
        let title = "A long title with some 漢字 inside";
        for role in [Role::LaneHeading, Role::GoalHeading] {
            for width in [2, 10, 17, 30] {
                let clipped = painter.scaled_heading(title, role, Some(width)).unwrap();
                assert!(
                    crate::table::visible_width(&clipped) <= width,
                    "{role:?}: {clipped:?}"
                );
                assert!(clipped.contains('…'), "{role:?}: {clipped:?}");
            }
        }
    }

    #[test]
    fn goal_hues_alternate_between_two_triad_turns() {
        let project = Rgb::parse_hex("#4e9af1").unwrap();
        let hues: Vec<Rgb> = (0..4).map(|n| goal_hue(project, n).unwrap()).collect();
        assert_eq!(hues[0], project.rotate_hue(120.0));
        assert_eq!(hues[1], project.rotate_hue(-120.0));
        assert_eq!(hues[2], hues[0], "the third goal reuses the first hue");
        assert_eq!(hues[3], hues[1]);
        for (index, hue) in hues.iter().enumerate() {
            assert_ne!(*hue, project, "goal {index} must differ from its lane");
        }
        assert_ne!(hues[0], hues[1], "neighbours differ");
    }

    #[test]
    fn goal_hue_none_for_grey_project() {
        let grey = Rgb::parse_hex("#808080").unwrap();
        assert_eq!(goal_hue(grey, 0), None);
    }

    fn fraction(numerator: usize, denominator: usize) -> Fraction {
        Fraction {
            numerator,
            denominator,
        }
    }

    #[test]
    fn project_size_gives_the_largest_the_whole_scale_and_the_rest_less_on_a_log_scale() {
        assert_eq!(project_size(1671, 1671), fraction(1, 1));
        assert_eq!(
            project_size(0, 0),
            fraction(1, 1),
            "no tasks anywhere: nothing to compare"
        );
        assert_eq!(project_size(0, 1671), fraction(3, 5));
        assert_eq!(project_size(28, 1671), fraction(3, 4));
        assert_eq!(project_size(307, 1671), fraction(5, 6));
        let rank = |size| PROJECT_SIZES.iter().position(|step| *step == size).unwrap();
        let ranks: Vec<usize> = (0..=1671)
            .map(|total| rank(project_size(total, 1671)))
            .collect();
        assert!(
            ranks.windows(2).all(|pair| pair[0] <= pair[1]),
            "a bigger project never draws smaller"
        );
        assert_eq!(ranks.iter().copied().max(), Some(PROJECT_SIZES.len() - 1));
    }

    #[test]
    fn sized_text_scales_in_runs_as_long_as_kitty_widths_allow() {
        assert_eq!(PROJECT_SCALE, 2);
        let on = Painter::new(ColorMode::Always, Format::Pretty, false).with_text_sizing(true);
        let off = Painter::new(ColorMode::Always, Format::Pretty, false);
        assert_eq!(off.sized("yabridge", Some(fraction(3, 4))), "yabridge");
        assert_eq!(on.sized("yabridge", None), "yabridge");
        let sized = on.sized("yabridge", Some(fraction(3, 4)));
        assert_eq!(sized, "\x1b]66;s=2:n=3:d=4:w=6:v=1;yabridge\x07");
        assert_eq!(crate::table::visible_width(&sized), 12);
        // Nine cells at 3/4 fill seven scaled cells; the rest starts a run, rounded up.
        let sized = on.sized("abcdefghijkl", Some(fraction(3, 4)));
        assert_eq!(
            sized,
            "\x1b]66;s=2:n=3:d=4:w=7:v=1;abcdefghi\x07\x1b]66;s=2:n=3:d=4:w=3:v=1;jkl\x07"
        );
        assert_eq!(crate::table::visible_width(&sized), 20);
        assert_eq!(
            on.sized("photos", Some(fraction(3, 5))),
            "\x1b]66;s=2:n=3:d=5:w=4:v=1;photos\x07"
        );
        // The whole scale needs no fraction or width, so a long name stays one run.
        let sized = on.sized("material", Some(fraction(1, 1)));
        assert_eq!(sized, "\x1b]66;s=2;material\x07");
        assert_eq!(crate::table::visible_width(&sized), 16);
        for &step in &PROJECT_SIZES[..PROJECT_SIZES.len() - 1] {
            assert!(step.numerator < step.denominator);
            let long = "x".repeat(40);
            let runs = on.sized(&long, Some(step));
            for width in runs.split(":w=").skip(1) {
                let width: usize = width.split(':').next().unwrap().parse().unwrap();
                assert!((1..=7).contains(&width), "{runs:?}");
            }
        }
    }

    #[test]
    fn a_project_prefix_brightens_with_recent_change() {
        let palette = Palette::parse("fg=#e5e3d7 bg=#13140d cyan=#00d7ff").unwrap();
        let today = day(2026, Month::September, 6);
        let recency = Recency::new(today, &palette);
        let titles = TitleScale::new(&palette);
        let painter = Painter::new(ColorMode::Always, Format::Pretty, false)
            .with_recency(recency)
            .with_title_scale(titles);
        let teal = Rgb::parse_hex("#2a9d8f").unwrap();
        let ages = [0, 1, 7, 30, 400];
        let shades: Vec<Rgb> = ages
            .iter()
            .map(|age| {
                titles.color(
                    teal,
                    recency.warmth(When::On(today - ::time::Duration::days(*age))),
                )
            })
            .collect();
        let lightness: Vec<f64> = shades.iter().map(|shade| shade.lightness()).collect();
        assert!(
            lightness.windows(2).all(|pair| pair[0] > pair[1]),
            "{lightness:?}"
        );
        assert_eq!(recency.warmth(When::Today), Activity::HOT);
        assert_eq!(
            recency.warmth(When::On(today - ::time::Duration::days(400))),
            Activity::COLD
        );
        let when = When::On(today - ::time::Duration::days(7));
        let shade = shades[2];
        assert_eq!(
            painter.paint(Style::ProjectActivity { color: teal, when }, "x"),
            format!("\x1b[38;2;{};{};{}mx\x1b[0m", shade.r, shade.g, shade.b)
        );
        let bare = Painter::new(ColorMode::Always, Format::Pretty, false);
        assert_eq!(
            bare.paint(Style::ProjectActivity { color: teal, when }, "x"),
            bare.paint(Style::Project(teal), "x"),
            "without a recency and a title scale the prefix keeps its project colour"
        );
    }
}
