//! Icons and small controls in the terminal style of the theme.

use crate::theme::{bold, regular, t};
use eframe::egui::{
    self, Color32, CursorIcon, FontId, Frame, Margin, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind,
    Ui, WidgetInfo, pos2, vec2,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Plus,
    Sliders,
    Send,
    Stop,
    Copy,
    Check,
    Edit,
    Lock,
    Trash,
    Close,
    Down,
    Up,
    Right,
    Left,
    Power,
    Eject,
    Retry,
    Side,
    File,
    Video,
    Chats,
    Folder,
    Expand,
    Shrink,
    Undo,
    Redo,
    Talk,
    Bell,
    Bolt,
    Play,
    Pause,
    Next,
    Back,
    Link,
    Piece,
    Search,
    Home,
    Note,
    Heart,
    /// It is red in every place.
    HeartFull,
    Shuffle,
    Repeat,
    RepeatOne,
    Radio,
    List,
    Lyrics,
    Volume,
    VolumeOff,
    Wave,
    Pin,
    Branch,
    Light,
    Web,
    Terminal,
    Shield,
    Picture,
    Hand,
    Plan,
    Warning,
}

/// The icons that an extension can use for its buttons.
const NAMED: [(&str, Icon); 44] = [
    ("add", Icon::Plus),
    ("back", Icon::Back),
    ("bell", Icon::Bell),
    ("bolt", Icon::Bolt),
    ("branch", Icon::Branch),
    ("check", Icon::Check),
    ("close", Icon::Close),
    ("copy", Icon::Copy),
    ("down", Icon::Down),
    ("up", Icon::Up),
    ("edit", Icon::Edit),
    ("expand", Icon::Expand),
    ("file", Icon::File),
    ("folder", Icon::Folder),
    ("heart", Icon::Heart),
    ("heart-full", Icon::HeartFull),
    ("home", Icon::Home),
    ("left", Icon::Left),
    ("link", Icon::Link),
    ("list", Icon::List),
    ("lock", Icon::Lock),
    ("lyrics", Icon::Lyrics),
    ("next", Icon::Next),
    ("note", Icon::Note),
    ("pause", Icon::Pause),
    ("picture", Icon::Picture),
    ("play", Icon::Play),
    ("power", Icon::Power),
    ("radio", Icon::Radio),
    ("repeat", Icon::Repeat),
    ("repeat-one", Icon::RepeatOne),
    ("retry", Icon::Retry),
    ("right", Icon::Right),
    ("search", Icon::Search),
    ("send", Icon::Send),
    ("settings", Icon::Sliders),
    ("shrink", Icon::Shrink),
    ("shuffle", Icon::Shuffle),
    ("stop", Icon::Stop),
    ("trash", Icon::Trash),
    ("volume", Icon::Volume),
    ("volume-off", Icon::VolumeOff),
    ("wave", Icon::Wave),
    ("web", Icon::Web),
];

/// Draws lines on a 24 by 24 grid.
pub fn draw<'a>(lines: impl Iterator<Item = &'a [(f32, f32)]>, painter: &Painter, rect: Rect, color: Color32) {
    let k = rect.width() / 24.0;
    let stroke = Stroke::new((1.8 * k).max(1.0), color);
    for line in lines {
        let points = line.iter().map(|&(x, y)| rect.min + vec2(x, y) * k).collect();
        painter.add(Shape::line(points, stroke));
    }
}

impl Icon {
    pub fn named(name: &str) -> Option<Self> {
        NAMED.iter().find(|(n, _)| *n == name).map(|(_, icon)| *icon)
    }

    /// Lines on a 24 by 24 grid.
    fn lines(self) -> &'static [&'static [(f32, f32)]] {
        match self {
            Icon::Plus => &[&[(12., 5.), (12., 19.)], &[(5., 12.), (19., 12.)]],
            Icon::Sliders => &[
                &[(4., 7.), (13., 7.)],
                &[(17., 7.), (20., 7.)],
                &[(13., 4.5), (17., 4.5), (17., 9.5), (13., 9.5), (13., 4.5)],
                &[(4., 17.), (7., 17.)],
                &[(11., 17.), (20., 17.)],
                &[(7., 14.5), (11., 14.5), (11., 19.5), (7., 19.5), (7., 14.5)],
            ],
            Icon::Send => &[&[(4., 12.), (20., 12.)], &[(13., 5.), (20., 12.), (13., 19.)]],
            Icon::Stop => &[&[(6., 6.), (18., 6.), (18., 18.), (6., 18.), (6., 6.)]],
            Icon::Copy => &[
                &[(9., 9.), (20., 9.), (20., 20.), (9., 20.), (9., 9.)],
                &[(5., 15.), (4., 15.), (4., 4.), (15., 4.), (15., 5.)],
            ],
            Icon::Undo => &[
                &[(8., 5.), (4., 9.), (8., 13.)],
                &[(4., 9.), (15., 9.), (18.5, 10.5), (20., 14.), (18.5, 17.5), (15., 19.), (9., 19.)],
            ],
            Icon::Redo => &[
                &[(16., 5.), (20., 9.), (16., 13.)],
                &[(20., 9.), (9., 9.), (5.5, 10.5), (4., 14.), (5.5, 17.5), (9., 19.), (15., 19.)],
            ],
            // A microphone that is held.
            Icon::Lyrics => &[
                &[(11., 8.), (11.6, 5.4), (13.6, 3.6), (16.2, 3.4), (18.6, 4.6), (20.4, 7.), (20.4, 9.8), (18.8, 12.), (16., 13.), (11., 8.)],
                &[(11.3, 8.3), (3.5, 18.), (6., 20.5), (15.7, 12.7)],
            ],
            Icon::Volume => &[
                &[(4., 9.5), (7.5, 9.5), (12., 5.5), (12., 18.5), (7.5, 14.5), (4., 14.5), (4., 9.5)],
                &[(15.5, 9.), (17., 12.), (15.5, 15.)],
                &[(18.5, 6.), (21., 12.), (18.5, 18.)],
            ],
            Icon::VolumeOff => &[
                &[(4., 9.5), (7.5, 9.5), (12., 5.5), (12., 18.5), (7.5, 14.5), (4., 14.5), (4., 9.5)],
                &[(16., 9.5), (21., 14.5)],
                &[(21., 9.5), (16., 14.5)],
            ],
            Icon::Wave => &[
                &[(4., 10.), (4., 14.)],
                &[(8., 6.5), (8., 17.5)],
                &[(12., 3.5), (12., 20.5)],
                &[(16., 8.), (16., 16.)],
                &[(20., 10.), (20., 14.)],
            ],
            Icon::Check => &[&[(5., 12.5), (10., 17.5), (19., 7.)]],
            Icon::Lock => &[
                &[(5., 11.), (19., 11.), (19., 20.), (5., 20.), (5., 11.)],
                &[(8., 11.), (8., 7.5), (9.2, 5.2), (12., 4.), (14.8, 5.2), (16., 7.5), (16., 11.)],
                &[(12., 14.5), (12., 16.5)],
            ],
            Icon::Edit => &[&[(4., 20.), (5., 15.), (16., 4.), (20., 8.), (9., 19.), (4., 20.)]],
            Icon::Trash => &[
                &[(4., 7.), (20., 7.)],
                &[(9., 7.), (9., 4.), (15., 4.), (15., 7.)],
                &[(6., 7.), (7., 20.), (17., 20.), (18., 7.)],
            ],
            Icon::Close => &[&[(6., 6.), (18., 18.)], &[(18., 6.), (6., 18.)]],
            Icon::Up => &[&[(6., 15.), (12., 9.), (18., 15.)]],
            Icon::Down => &[&[(6., 9.), (12., 15.), (18., 9.)]],
            Icon::Right => &[&[(9., 6.), (15., 12.), (9., 18.)]],
            Icon::Left => &[&[(15., 6.), (9., 12.), (15., 18.)]],
            Icon::Power => &[
                &[(12., 3.), (12., 11.)],
                &[(7., 6.5), (4.6, 10.), (4.4, 14.), (6.6, 18.), (10., 20.), (14., 20.), (17.4, 18.), (19.6, 14.), (19.4, 10.), (17., 6.5)],
            ],
            Icon::Side => &[&[(4., 5.), (20., 5.), (20., 19.), (4., 19.), (4., 5.)], &[(9.5, 5.), (9.5, 19.)]],
            Icon::File => &[
                &[(6., 3.), (14., 3.), (19., 8.), (19., 21.), (6., 21.), (6., 3.)],
                &[(14., 3.), (14., 8.), (19., 8.)],
            ],
            Icon::Video => &[
                &[(3., 6.), (15., 6.), (15., 18.), (3., 18.), (3., 6.)],
                &[(15., 11.), (21., 7.), (21., 17.), (15., 13.)],
            ],
            Icon::Chats => &[&[(4., 7.), (20., 7.)], &[(4., 12.), (20., 12.)], &[(4., 17.), (14., 17.)]],
            Icon::Folder => &[&[(3., 19.), (3., 5.), (9., 5.), (11.5, 8.), (21., 8.), (21., 19.), (3., 19.)]],
            Icon::Expand => &[
                &[(14., 4.), (20., 4.), (20., 10.)],
                &[(20., 4.), (13.5, 10.5)],
                &[(10., 20.), (4., 20.), (4., 14.)],
                &[(4., 20.), (10.5, 13.5)],
            ],
            Icon::Shrink => &[
                &[(13.5, 4.5), (13.5, 10.5), (19.5, 10.5)],
                &[(20., 4.), (13.5, 10.5)],
                &[(10.5, 19.5), (10.5, 13.5), (4.5, 13.5)],
                &[(4., 20.), (10.5, 13.5)],
            ],
            Icon::Talk => &[&[(4., 5.), (20., 5.), (20., 16.), (12., 16.), (8., 20.), (8., 16.), (4., 16.), (4., 5.)]],
            Icon::Bell => &[
                &[(4., 17.), (6.5, 14.), (6.5, 9.5), (8.2, 6.), (12., 4.3), (15.8, 6.), (17.5, 9.5), (17.5, 14.), (20., 17.), (4., 17.)],
                &[(10., 20.), (14., 20.)],
            ],
            Icon::Bolt => &[&[(13., 3.), (5., 13.5), (11., 13.5), (10., 21.), (19., 10.5), (13., 10.5), (13., 3.)]],
            Icon::Play => &[&[(7., 4.5), (19., 12.), (7., 19.5), (7., 4.5)]],
            Icon::Pause => &[&[(8.5, 5.), (8.5, 19.)], &[(15.5, 5.), (15.5, 19.)]],
            Icon::Next => &[&[(6., 5.), (15., 12.), (6., 19.), (6., 5.)], &[(19., 5.), (19., 19.)]],
            Icon::Back => &[&[(18., 5.), (9., 12.), (18., 19.), (18., 5.)], &[(5., 5.), (5., 19.)]],
            Icon::Link => &[
                &[(11., 5.), (5., 5.), (5., 19.), (19., 19.), (19., 13.)],
                &[(14., 4.), (20., 4.), (20., 10.)],
                &[(20., 4.), (11., 13.)],
            ],
            Icon::Piece => &[&[
                (4., 8.), (9., 8.), (9., 5.5), (10.5, 4.), (13.5, 4.), (15., 5.5), (15., 8.), (20., 8.), (20., 20.), (4., 20.), (4., 8.),
            ]],
            Icon::Search => &[
                &[(10.5, 4.), (15., 6.), (17., 10.5), (15., 15.), (10.5, 17.), (6., 15.), (4., 10.5), (6., 6.), (10.5, 4.)],
                &[(15.3, 15.3), (20., 20.)],
            ],
            Icon::Home => &[&[(4., 11.), (12., 4.), (20., 11.)], &[(6., 9.5), (6., 20.), (18., 20.), (18., 9.5)], &[(10., 20.), (10., 14.), (14., 14.), (14., 20.)]],
            Icon::Note => &[
                &[(9., 17.5), (9., 5.), (19., 3.), (19., 15.5)],
                &[(9., 17.5), (8., 15.5), (5.5, 15.5), (4., 17.5), (5.5, 19.5), (8., 19.5), (9., 17.5)],
                &[(19., 15.5), (18., 13.5), (15.5, 13.5), (14., 15.5), (15.5, 17.5), (18., 17.5), (19., 15.5)],
            ],
            Icon::Heart | Icon::HeartFull => &[&[
                (12., 20.), (4.5, 12.5), (3.5, 8.5), (5.5, 5.5), (9., 5.), (12., 8.), (15., 5.), (18.5, 5.5), (20.5, 8.5), (19.5, 12.5), (12., 20.),
            ]],
            Icon::Shuffle => &[
                &[(4., 7.), (8., 7.), (15., 17.), (20., 17.)],
                &[(4., 17.), (8., 17.), (10., 14.2)],
                &[(13., 9.8), (15., 7.), (20., 7.)],
                &[(17.5, 4.5), (20., 7.), (17.5, 9.5)],
                &[(17.5, 14.5), (20., 17.), (17.5, 19.5)],
            ],
            Icon::Repeat => &[
                &[(4., 12.), (4., 7.), (20., 7.)],
                &[(17., 4.), (20., 7.), (17., 10.)],
                &[(20., 12.), (20., 17.), (4., 17.)],
                &[(7., 14.), (4., 17.), (7., 20.)],
            ],
            Icon::RepeatOne => &[
                &[(4., 12.), (4., 7.), (20., 7.)],
                &[(17., 4.), (20., 7.), (17., 10.)],
                &[(20., 12.), (20., 17.), (4., 17.)],
                &[(7., 14.), (4., 17.), (7., 20.)],
                &[(10.5, 10.5), (12.2, 9.5), (12.2, 14.5)],
            ],
            Icon::Radio => &[
                &[(12., 10.5), (13.5, 12.), (12., 13.5), (10.5, 12.), (12., 10.5)],
                &[(8., 8.), (6.5, 12.), (8., 16.)],
                &[(16., 8.), (17.5, 12.), (16., 16.)],
                &[(5., 5.), (2.5, 12.), (5., 19.)],
                &[(19., 5.), (21.5, 12.), (19., 19.)],
            ],
            Icon::Pin => &[&[(8., 4.), (16., 4.)], &[(9.5, 4.), (9.5, 10.), (6.5, 14.), (17.5, 14.), (14.5, 10.), (14.5, 4.)], &[(12., 14.), (12., 20.)]],
            Icon::Branch => &[&[(7., 4.), (7., 20.)], &[(7., 15.), (10., 12.), (14., 12.), (17., 9.), (17., 4.)]],
            Icon::Light => &[
                &[(9., 15.5), (8.4, 13.2), (6.2, 11.), (5.4, 8.), (6.4, 4.8), (8.8, 2.6), (12., 1.8), (15.2, 2.6), (17.6, 4.8), (18.6, 8.), (17.8, 11.), (15.6, 13.2), (15., 15.5), (9., 15.5)],
                &[(9.5, 19.), (14.5, 19.)],
            ],
            Icon::Web => &[
                &[(12., 3.), (16.5, 4.2), (19.8, 7.5), (21., 12.), (19.8, 16.5), (16.5, 19.8), (12., 21.), (7.5, 19.8), (4.2, 16.5), (3., 12.), (4.2, 7.5), (7.5, 4.2), (12., 3.)],
                &[(12., 3.), (9., 7.), (8., 12.), (9., 17.), (12., 21.), (15., 17.), (16., 12.), (15., 7.), (12., 3.)],
                &[(3., 12.), (21., 12.)],
            ],
            Icon::Terminal => &[&[(4., 6.), (10., 12.), (4., 18.)], &[(12., 18.), (20., 18.)]],
            Icon::Shield => &[&[(12., 3.), (19.5, 5.8), (19.5, 11.5), (17.5, 16.5), (12., 21.), (6.5, 16.5), (4.5, 11.5), (4.5, 5.8), (12., 3.)]],
            Icon::Hand => &[
                &[(8., 12.), (8., 6.), (9.2, 4.8), (10.5, 6.), (10.5, 11.)],
                &[(10.5, 6.), (10.5, 4.), (11.8, 2.8), (13., 4.), (13., 11.)],
                &[(13., 5.5), (14.3, 4.3), (15.6, 5.5), (15.6, 11.5)],
                &[(15.6, 8.), (16.9, 6.9), (18.2, 8.), (18.2, 15.), (16.8, 19.), (13.5, 21.), (10.5, 20.6), (8., 18.8), (4.6, 14.2), (4.8, 12.6), (6.4, 12.4), (8., 14.2), (8., 12.)],
            ],
            Icon::Plan => &[
                &[(5., 3.), (19., 3.), (19., 21.), (5., 21.), (5., 3.)],
                &[(8.5, 8.), (15.5, 8.)],
                &[(8.5, 12.), (15.5, 12.)],
                &[(8.5, 16.), (12.5, 16.)],
            ],
            Icon::Warning => &[&[(12., 3.5), (21.5, 20.), (2.5, 20.), (12., 3.5)], &[(12., 10.), (12., 14.5)], &[(12., 16.8), (12., 17.6)]],
            Icon::Picture => &[
                &[(3., 5.), (21., 5.), (21., 19.), (3., 19.), (3., 5.)],
                &[(3., 16.5), (9., 11.), (13.5, 15.5), (16., 13.), (21., 17.)],
                &[(15.5, 8.5), (16.5, 9.5), (15.5, 10.5), (14.5, 9.5), (15.5, 8.5)],
            ],
            Icon::List => &[&[(9., 6.), (20., 6.)], &[(9., 12.), (20., 12.)], &[(9., 18.), (20., 18.)], &[(4., 6.), (5., 6.)], &[(4., 12.), (5., 12.)], &[(4., 18.), (5., 18.)]],
            Icon::Eject => &[&[(5., 14.), (12., 6.), (19., 14.), (5., 14.)], &[(5., 19.), (19., 19.)]],
            Icon::Retry => &[
                &[(19.5, 14.), (17.4, 18.), (14., 20.), (10., 20.), (6.6, 18.), (4.4, 14.), (4.6, 10.), (7., 6.5), (11., 5.), (15., 5.6), (19., 9.)],
                &[(19., 4.), (19., 9.), (14., 9.)],
            ],
        }
    }

    pub fn paint(self, painter: &Painter, rect: Rect, color: Color32) {
        let color = if self == Icon::HeartFull { t().error } else { color };
        if self == Icon::HeartFull {
            // Its middle sees every point of the edge, so triangles from there fill it.
            let mut fill = egui::Mesh::default();
            let k = rect.width() / 24.0;
            fill.colored_vertex(rect.min + vec2(12.0, 12.0) * k, color);
            for (x, y) in self.lines()[0] {
                fill.colored_vertex(rect.min + vec2(*x, *y) * k, color);
            }
            for i in 1..self.lines()[0].len() as u32 {
                fill.add_triangle(0, i, i + 1);
            }
            painter.add(fill);
        }
        draw(self.lines().iter().copied(), painter, rect, color);
    }
}

/// Huli's icon: a fox head in two colors.
pub fn fox(painter: &Painter, rect: Rect) {
    let t = t();
    let k = rect.width() / 24.0;
    let p = |x: f32, y: f32| rect.min + vec2(x, y) * k;
    let fill = |points: Vec<Pos2>, c| painter.add(Shape::convex_polygon(points, c, Stroke::NONE));
    fill(vec![p(3., 2.), p(11., 8.), p(4., 13.)], t.fox);
    fill(vec![p(21., 2.), p(20., 13.), p(13., 8.)], t.fox);
    fill(vec![p(6., 7.5), p(18., 7.5), p(21.5, 13.5), p(12., 22.), p(2.5, 13.5)], t.fox);
    fill(vec![p(2.5, 13.5), p(10., 15.), p(12., 22.)], t.fox_cheek);
    fill(vec![p(21.5, 13.5), p(12., 22.), p(14., 15.)], t.fox_cheek);
    fill(vec![p(10.4, 19.), p(13.6, 19.), p(12., 22.)], t.fox_eye);
    for x in [8.2, 15.8] {
        painter.circle_filled(p(x, 12.6), 1.1 * k, t.fox_eye);
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// Bordered, on a panel.
    Normal,
    /// Smaller and dim.
    Small,
    /// No border until hovered.
    Quiet,
    /// A line in the sidebar or a menu: no border, normal size.
    Row,
    /// The send button.
    Primary,
    /// Turned on.
    On,
    /// Turned on, without a border: in another color, with a dot below it.
    Dot,
    /// The one that matters most, as a full circle.
    Main,
    /// A large icon that is easy to find, such as the one that closes a panel.
    Large,
}

pub struct Button<'a> {
    icon: Option<Icon>,
    text: &'a str,
    /// The name for screen readers and tooltips, when there is no text.
    name: &'a str,
    kind: Kind,
    enabled: bool,
    width: Option<f32>,
    trailing: Option<Icon>,
    color: Option<Color32>,
}

pub fn button(text: &str) -> Button<'_> {
    Button { icon: None, text, name: text, kind: Kind::Normal, enabled: true, width: None, trailing: None, color: None }
}

pub fn icon_button(icon: Icon, name: &str) -> Button<'_> {
    Button { icon: Some(icon), text: "", name, kind: Kind::Quiet, enabled: true, width: None, trailing: None, color: None }
}

impl<'a> Button<'a> {
    /// Another name for screen readers.
    pub fn named(mut self, name: &'a str) -> Self {
        self.name = name;
        self
    }
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    pub fn trailing(mut self, icon: Icon) -> Self {
        self.trailing = Some(icon);
        self
    }
    /// Another color for the text and the border.
    pub fn color(mut self, color: Option<Color32>) -> Self {
        self.color = color;
        self
    }
    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Fills this width, with the text on the left.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let t = t();
        let small = matches!(self.kind, Kind::Small | Kind::Quiet | Kind::On | Kind::Dot | Kind::Main);
        let size = if small { t.small } else { t.text };
        let font = if self.kind == Kind::Primary { bold(size) } else { regular(size) };
        let pad = match (small, self.text.is_empty()) {
            _ if self.kind == Kind::Large => vec2(4.0, 4.0),
            _ if self.kind == Kind::Main => vec2(10.0, 10.0),
            (_, true) => vec2(5.0, 5.0),
            (true, _) => vec2(9.0, 3.0),
            _ => vec2(10.0, 5.0),
        };
        let icon = if self.kind == Kind::Large { 20.0 } else if small { 13.0 } else { 14.0 };
        let gap = 6.0;
        let icons = [self.icon, self.trailing].iter().flatten().count() as f32;
        let gaps = if self.text.is_empty() { 0.0 } else { gap * icons };
        let room = self.width.map_or(f32::INFINITY, |w| w - pad.x * 2.0 - icons * icon - gaps);
        let galley = elided(ui, self.text, font, Color32::PLACEHOLDER, room);
        let text = if self.text.is_empty() { egui::Vec2::ZERO } else { galley.size() };
        let natural = vec2(text.x + icons * icon + gaps, text.y.max(icon)) + pad * 2.0;
        let sense = if self.enabled { Sense::click() } else { Sense::hover() };
        let (rect, mut response) = ui.allocate_exact_size(vec2(self.width.unwrap_or(natural.x), natural.y), sense);
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, self.enabled, self.name));
        if self.enabled {
            response = response.on_hover_cursor(CursorIcon::PointingHand);
        }
        if self.text.is_empty() {
            response = response.on_hover_text(self.name);
        }
        if ui.is_rect_visible(rect) {
            let hot = self.enabled && (response.hovered() || response.has_focus());
            let (fill, line, ink) = match self.kind {
                Kind::Primary => (t.accent, t.accent, t.accent_ink),
                Kind::Normal => (t.surface, if hot { t.muted } else { t.line }, t.ink),
                Kind::On => (t.surface, t.muted, t.ink),
                Kind::Main => (if hot { t.accent } else { t.ink }, Color32::TRANSPARENT, t.bg),
                Kind::Dot => (if hot { t.surface } else { Color32::TRANSPARENT }, Color32::TRANSPARENT, t.lit()),
                Kind::Small => (t.bg, if hot { t.muted } else { t.line }, if hot { t.ink } else { t.muted }),
                Kind::Row => {
                    (if hot { t.surface } else { Color32::TRANSPARENT }, Color32::TRANSPARENT, if hot { t.ink } else { t.muted })
                }
                Kind::Large => (if hot { t.surface } else { Color32::TRANSPARENT }, if hot { t.muted } else { Color32::TRANSPARENT }, t.ink),
                Kind::Quiet if hot => (t.surface, t.line, t.ink),
                Kind::Quiet => (Color32::TRANSPARENT, Color32::TRANSPARENT, t.muted),
            };
            let (line, ink) = self.color.map_or((line, ink), |c| (if self.kind == Kind::Dot { line } else { c }, c));
            let fade = |c: Color32| if self.enabled { c } else { c.gamma_multiply(0.45) };
            let p = ui.painter();
            let round = if self.kind == Kind::Main { rect.height() / 2.0 } else { t.radius * 0.6 };
            p.rect(rect, round, fade(fill), Stroke::new(1.0, fade(line)), StrokeKind::Inside);
            if self.kind == Kind::Dot {
                p.circle_filled(pos2(rect.center().x, rect.bottom() - 2.0), 1.5, fade(self.color.unwrap_or(t.accent)));
            }
            // A switch has its word in the middle, and a line of a menu at its start.
            let free = if matches!(self.kind, Kind::On | Kind::Small) { (rect.width() - natural.x).max(0.0) / 2.0 } else { 0.0 };
            let mut x = rect.left() + pad.x + free;
            let icon_at = |x: f32| Rect::from_center_size(pos2(x + icon / 2.0, rect.center().y), vec2(icon, icon));
            if let Some(i) = self.icon {
                i.paint(p, icon_at(x), fade(ink));
                x += icon + gap;
            }
            if !self.text.is_empty() {
                p.galley(pos2(x, rect.center().y - text.y / 2.0).round(), galley, fade(ink));
            }
            if let Some(i) = self.trailing {
                i.paint(p, icon_at(rect.right() - pad.x - icon), fade(ink));
            }
        }
        response
    }
}

/// One line of text, cut with "…" at `width`.
pub fn elided(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.fonts_mut(|f| f.layout_job(job))
}

/// The same line, slanted.
pub fn slanted(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let format = egui::TextFormat { italics: true, ..egui::TextFormat::simple(font, color) };
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.fonts_mut(|f| f.layout_job(job))
}

/// Plain text with the theme's line height.
pub fn text(ui: &mut Ui, s: impl Into<String>, size: f32, color: Color32) -> Response {
    let format = egui::TextFormat {
        font_id: regular(size),
        color,
        line_height: Some((size * t().line_height).round()),
        ..Default::default()
    };
    ui.add(egui::Label::new(egui::text::LayoutJob::single_section(s.into(), format)).wrap())
}

pub fn panel(fill: Color32, line: Color32, margin: Margin) -> Frame {
    Frame::new().fill(fill).stroke(Stroke::new(1.0, line)).corner_radius(t().radius).inner_margin(margin)
}

/// A one-line input: a filled line, with a border while it has the cursor.
pub fn input(ui: &mut Ui, value: &mut String, hint: &str, width: f32) -> Response {
    let t = t();
    let id = ui.next_auto_id();
    let line = if ui.memory(|m| m.has_focus(id)) { t.line } else { t.surface };
    panel(t.surface, line, Margin::symmetric(9, 5))
        .show(ui, |ui| {
            egui::TextEdit::singleline(value)
                .id(id)
                .hint_text(egui::RichText::new(hint).color(t.muted))
                .frame(Frame::NONE)
                .margin(Margin::ZERO)
                .align(egui::Align2::LEFT_CENTER)
                .desired_width(width - 20.0)
                .show(ui)
                .response
                .response
        })
        .inner
}

/// Icons in one frame, of which one is chosen. Returns the one that was clicked. All but the first can be
/// switched off, for a reason.
pub fn pair(ui: &mut Ui, all: &[(Icon, &str)], now: usize, why_not: Option<&str>) -> Option<usize> {
    let t = t();
    let cell = vec2(28.0, 23.0);
    let (r, _) = ui.allocate_exact_size(vec2(cell.x * all.len() as f32, cell.y), Sense::hover());
    let mut clicked = None;
    for (i, (icon, name)) in all.iter().enumerate() {
        let can = i == 0 || why_not.is_none();
        let place = Rect::from_min_size(r.min + vec2(cell.x * i as f32, 0.0), cell);
        let response = ui.interact(place, ui.scope_id().with(("pair", name)), if can { Sense::click() } else { Sense::hover() });
        response.widget_info(|| WidgetInfo::selected(egui::Role::RadioButton, can, i == now, *name));
        let hot = can && response.hovered();
        if i == now {
            ui.painter().rect_filled(place.shrink(1.0), t.radius * 0.6, t.raised);
            ui.painter().hline(place.shrink2(vec2(7.0, 0.0)).x_range(), place.bottom() - 2.5, Stroke::new(1.5, t.accent));
        }
        let color = if i == now || hot { t.ink } else { t.muted.gamma_multiply(if can { 1.0 } else { 0.45 }) };
        icon.paint(ui.painter(), Rect::from_center_size(place.center() - vec2(0.0, 1.0), vec2(13.0, 13.0)), color);
        let response = response.on_hover_text(why_not.filter(|_| !can).unwrap_or(name));
        if can && response.on_hover_cursor(CursorIcon::PointingHand).clicked() && i != now {
            clicked = Some(i);
        }
    }
    ui.painter().rect_stroke(r, t.radius * 0.6, Stroke::new(1.0, t.line), StrokeKind::Inside);
    clicked
}

/// A few choices next to each other. Returns the clicked one.
pub fn choices<T: Copy + PartialEq>(ui: &mut Ui, now: T, options: &[(T, String)]) -> Option<T> {
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (value, name) in options {
            let kind = if *value == now { Kind::On } else { Kind::Quiet };
            let r = button(name).kind(kind).show(ui);
            r.widget_info(|| WidgetInfo::selected(egui::Role::RadioButton, true, *value == now, name));
            if r.clicked() {
                picked = Some(*value);
            }
        }
    });
    picked
}
