//! A Word document with all its styles resolved. Lengths are in points.

use crate::doc::Picture;
use std::collections::HashMap;
use std::rc::Rc;

pub type Rgb = [u8; 3];

#[derive(Default)]
pub struct Doc {
    pub sections: Vec<Section>,
    pub notes: HashMap<String, Vec<Item>>,
    pub images: Vec<Picture>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub lang: Option<String>,
    /// 15 since Word 2013, 12 to 14 before.
    pub compat: u32,
    pub tab: f32,
    pub even_odd: bool,
    /// Spacings between paragraphs add up instead of keeping the largest.
    pub add_up: bool,
    /// Word left marks where its own pages ended.
    pub hints: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Start {
    NextPage,
    Continuous,
    Even,
    Odd,
}

#[derive(Clone)]
pub struct Section {
    pub w: f32,
    pub h: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
    pub header: f32,
    pub footer: f32,
    /// Width of each column and the space after it.
    pub cols: Vec<(f32, f32)>,
    pub col_line: bool,
    pub start: Start,
    pub title_page: bool,
    /// Default, first, even.
    pub headers: [Option<Rc<Vec<Item>>>; 3],
    pub footers: [Option<Rc<Vec<Item>>>; 3],
    pub first_number: Option<u32>,
    pub number_format: String,
    pub valign: VAlign,
    pub items: Vec<Item>,
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum VAlign {
    #[default]
    Top,
    Center,
    Bottom,
}

#[derive(Clone)]
pub enum Item {
    Para(Para),
    Table(Table),
}

#[derive(Clone)]
pub struct Para {
    pub fmt: ParaFmt,
    pub runs: Vec<Run>,
    pub label: Option<Label>,
    /// Format of the paragraph mark: it gives its height to an empty paragraph.
    pub mark: Rc<RunFmt>,
}

#[derive(Clone)]
pub struct Label {
    pub text: String,
    pub fmt: Rc<RunFmt>,
    /// Followed by a tab, a space, or nothing.
    pub after: After,
    pub align: Align,
}

#[derive(Clone, Copy, PartialEq)]
pub enum After {
    Tab,
    Space,
    Nothing,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
    /// The last line is stretched too.
    Distribute,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Line {
    /// Multiple of the natural height of the line.
    Auto(f32),
    AtLeast(f32),
    Exactly(f32),
    /// Multiple of the line of a slide: 1.2 times the size for every font, and the room goes over the text.
    Slide(f32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TabKind {
    Left,
    Center,
    Right,
    Decimal,
    Bar,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tab {
    pub at: f32,
    pub kind: TabKind,
    pub leader: Option<char>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Border {
    pub width: f32,
    pub space: f32,
    pub color: Rgb,
    pub kind: BorderKind,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BorderKind {
    Single,
    Double,
    Dotted,
    Dashed,
}

/// `None`: not stated. `Some(None)`: stated as absent.
pub type Edge = Option<Option<Border>>;

#[derive(Clone, PartialEq, Debug)]
pub struct ParaFmt {
    pub style: Rc<str>,
    pub align: Align,
    pub before: f32,
    pub after: f32,
    pub line: Line,
    pub left: f32,
    pub right: f32,
    pub first: f32,
    pub contextual: bool,
    /// Spacings decided by Word, as on a web page.
    pub auto_before: bool,
    pub auto_after: bool,
    pub keep_next: bool,
    pub keep_lines: bool,
    pub page_before: bool,
    pub widow: bool,
    pub rtl: bool,
    pub tabs: Vec<Tab>,
    /// Top, left, bottom, right, between.
    pub borders: [Edge; 5],
    pub shade: Option<Rgb>,
    pub outline: Option<u8>,
    pub num: Option<(Rc<str>, usize)>,
    pub frame: Option<Frame>,
}

/// A paragraph taken out of the text: drop capitals and old text frames.
#[derive(Clone, PartialEq, Debug)]
pub struct Frame {
    pub drop_lines: Option<u32>,
    pub w: Option<f32>,
    pub h: Option<f32>,
    pub x: Place,
    pub y: Place,
    pub gap: f32,
    /// Whether text may stand beside it.
    pub beside: bool,
}

impl Default for ParaFmt {
    fn default() -> Self {
        ParaFmt {
            style: Rc::from(""),
            align: Align::Left,
            before: 0.0,
            after: 0.0,
            line: Line::Auto(1.0),
            left: 0.0,
            right: 0.0,
            first: 0.0,
            contextual: false,
            auto_before: false,
            auto_after: false,
            keep_next: false,
            keep_lines: false,
            page_before: false,
            widow: true,
            rtl: false,
            tabs: Vec::new(),
            borders: [None; 5],
            shade: None,
            outline: None,
            num: None,
            frame: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Under {
    Single,
    Words,
    Double,
    Thick,
    Dotted,
    Dashed,
    Wave,
}

#[derive(Clone, PartialEq, Debug)]
pub struct RunFmt {
    pub font: Rc<str>,
    pub cs_font: Rc<str>,
    pub ea_font: Rc<str>,
    pub size: f32,
    pub cs_size: f32,
    pub bold: bool,
    pub italic: bool,
    pub cs_bold: bool,
    pub cs_italic: bool,
    pub under: Option<(Under, Option<Rgb>)>,
    pub strike: bool,
    pub double_strike: bool,
    pub color: Option<Rgb>,
    /// From 0, which leaves the place of the text empty, to 1.
    pub opacity: f32,
    /// The colour and the opacity of the outline of the letters.
    pub edge: Option<(Rgb, f32)>,
    pub back: Option<Rgb>,
    pub sup: bool,
    pub sub: bool,
    pub raise: f32,
    pub spacing: f32,
    pub scale: f32,
    pub caps: bool,
    pub small_caps: bool,
    pub hidden: bool,
    /// Pair kerning, for sizes from this one up.
    pub kern: Option<f32>,
    pub rtl: bool,
    pub border: Option<Border>,
}

impl Default for RunFmt {
    fn default() -> Self {
        RunFmt {
            font: Rc::from("Times New Roman"),
            cs_font: Rc::from("Times New Roman"),
            ea_font: Rc::from("Times New Roman"),
            size: 10.0,
            cs_size: 10.0,
            bold: false,
            italic: false,
            cs_bold: false,
            cs_italic: false,
            under: None,
            strike: false,
            double_strike: false,
            color: None,
            opacity: 1.0,
            edge: None,
            back: None,
            sup: false,
            sub: false,
            raise: 0.0,
            spacing: 0.0,
            scale: 1.0,
            caps: false,
            small_caps: false,
            hidden: false,
            kern: None,
            rtl: false,
            border: None,
        }
    }
}

#[derive(Clone)]
pub struct Run {
    pub fmt: Rc<RunFmt>,
    pub kind: Kind,
    pub link: Option<Rc<str>>,
}

#[derive(Clone)]
pub enum Kind {
    Text(String),
    Tab,
    /// A tab placed from the margins, as in recent headers: alignment.
    MarginTab(Align),
    Line,
    Page,
    Column,
    Shape(Rc<Shape>),
    Float(Rc<Float>),
    PageNumber,
    PageCount,
    /// Key of the note and its mark.
    Note(Rc<str>, String),
    /// Where a page of Word ended.
    Hint,
}

/// Something drawn, with its size.
#[derive(Clone)]
pub struct Shape {
    pub w: f32,
    pub h: f32,
    /// Degrees, clockwise, around its middle.
    pub turn: f32,
    pub what: What,
}

/// A shape with its text.
#[derive(Clone)]
pub struct Body {
    pub outline: Rc<Outline>,
    pub fill: Option<Rc<Paint>>,
    pub line: Option<Border>,
    /// Arrow heads at the start and at the end.
    pub heads: (bool, bool),
    pub text: Vec<Item>,
    pub inset: [f32; 4],
    pub valign: VAlign,
    /// The text reads downwards (90) or upwards (270).
    pub turned: f32,
}

#[derive(Clone)]
pub enum What {
    Image { id: usize, crop: [f32; 4] },
    Box(Body),
    /// Parts at their place inside the group.
    Group(Vec<(f32, f32, Shape)>),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Curve([f32; 6]),
    Close,
}

/// The line around a shape, from its top left corner.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Outline {
    pub segs: Vec<Seg>,
    /// A mere line, with nothing inside.
    pub open: bool,
    pub rect: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cap {
    Flat,
    Round,
    Square,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Join {
    Round,
    Bevel,
    Miter,
}

/// What draws the line of a shape. Dashes and gaps are in points.
#[derive(Clone, PartialEq, Debug)]
pub struct Pencil {
    pub width: f32,
    pub paint: Paint,
    pub dash: Vec<f32>,
    pub cap: Cap,
    pub join: Join,
}

/// How a shape is filled.
#[derive(Clone, PartialEq, Debug)]
pub enum Paint {
    /// Colour and opacity.
    Flat(Rgb, f32),
    /// Angle in degrees, then place, colour and opacity of each step.
    Blend(f32, Vec<(f32, Rgb, f32)>),
    /// The same steps in circles, from a point given as parts of the width and of the height.
    Round((f32, f32), Vec<(f32, Rgb, f32)>),
}


#[derive(Clone, Copy, PartialEq, Debug)]
pub enum From {
    Page,
    Margin,
    Column,
    Paragraph,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    At(From, f32),
    Align(From, Align),
    /// Percent of the space, in recent files.
    Middle(From, f32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Wrap {
    None,
    /// Text on both sides.
    Square,
    /// No text beside.
    TopBottom,
}

#[derive(Clone)]
pub struct Float {
    pub shape: Shape,
    pub x: Place,
    pub y: Place,
    pub wrap: Wrap,
    /// Distance to the text: top, right, bottom, left.
    pub dist: [f32; 4],
    pub behind: bool,
}

#[derive(Clone)]
pub struct Table {
    pub grid: Vec<f32>,
    pub indent: f32,
    pub align: Align,
    pub rows: Vec<Row>,
    /// Top, left, bottom, right, inside horizontal, inside vertical.
    pub borders: [Edge; 6],
    pub margins: [f32; 4],
    /// Space around each cell, which then has borders of its own.
    pub spacing: f32,
    pub fixed: bool,
    pub rtl: bool,
    pub float: Option<(Place, Place, [f32; 4])>,
}

#[derive(Clone)]
pub struct Row {
    pub cells: Vec<Cell>,
    pub height: Option<Line>,
    pub header: bool,
    pub whole: bool,
    /// Borders of this row in place of those of the table.
    pub borders: Option<[Edge; 6]>,
    /// Grid columns left empty before the first cell.
    pub skip: usize,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Merge {
    None,
    Start,
    Continue,
}

#[derive(Clone)]
pub struct Cell {
    pub span: usize,
    pub merge: Merge,
    pub width: Option<f32>,
    /// Top, left, bottom, right.
    pub borders: [Edge; 4],
    pub shade: Option<Rgb>,
    pub margins: [Option<f32>; 4],
    pub valign: VAlign,
    /// The text reads downwards (90) or upwards (270).
    pub turned: f32,
    pub items: Vec<Item>,
}
