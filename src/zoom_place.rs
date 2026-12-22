//! Where each text of a canvas is, exactly. GPUI rounds every length it lays out to a pixel of the
//! screen (a box, a padding, a gap, a row's height): through a slow zoom, a text it places drifts
//! from its card, then jumps back by a pixel or two. So a card's body is laid out once at zoom 1,
//! where nothing is drawn of it, and where its texts are there is multiplied by the zoom, never
//! rounded ([`Placing::body`]); a text that stands alone, a label or a title, is told its place
//! ([`Placing::of`]). What is not text stays on whole pixels, but follows: a block is moved by
//! whole pixels to where it was at zoom 1 ([`held`]), so that nothing adds up along a card.
//!
//! What is drawn is the same while the zoom goes on and once it rests: only the places at zoom 1
//! are kept through a gesture, not to lay a card out twice at each of its frames.
//!
//! [`crate::render::Scaled`] says what it holds; [`crate::zoom_text`] asks where it goes.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::*;

use crate::zoom_picture::{Budget, Drawing, Picture};

/// How far a text may be from where GPUI laid it out, in pixels: what it rounds adds up to less.
/// Further across, the text was scrolled, and stays where it is.
const SLACK: f32 = 6.;
/// The same of a block that stands free, down its card: all that is rounded above it.
const FREE: f32 = 400.;
/// The same for what lies in a box that ends with it: a quote, an alert, an embedded note.
pub const IN_A_BOX: f32 = 3.;

/// Where a text or a block of a card's body is from the body's corner, at zoom 1.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    at: Point<Pixels>,
    what: What,
}

/// What stands at a place: read again to know that the body is still the one laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    /// A text, of that many bytes.
    Text(usize),
    /// A block, that high.
    Block(Pixels),
}

impl What {
    /// Whether this, laid out at zoom 1, is `seen` at `zoom`.
    fn is(self, seen: Self, zoom: f32) -> bool {
        match (self, seen) {
            (Self::Text(was), Self::Text(is)) => was == is,
            (Self::Block(was), Self::Block(is)) => {
                let was = f32::from(was) * zoom;
                // Each line and each space of it is rounded.
                (was - f32::from(is)).abs() <= 8. + was * 0.15
            }
            _ => false,
        }
    }
}

/// The places of a card's body, once it was laid out at zoom 1: kept by the board from a frame to
/// the next through a gesture. And what it shows, when it was noted.
#[derive(Clone, Default)]
pub struct Places(
    Rc<RefCell<Option<Rc<[Place]>>>>,
    Rc<RefCell<Option<Rc<Picture>>>>,
);

impl Places {
    /// Whether the body is still to be laid out at zoom 1.
    pub fn are_new(&self) -> bool {
        self.0.borrow().is_none()
    }

    /// The body is to be laid out at zoom 1 again.
    pub fn forget(&self) {
        self.0.take();
    }

    /// What the body shows, noted whole.
    pub fn picture(&self) -> Option<Rc<Picture>> {
        self.1.borrow().clone()
    }

    pub fn forget_picture(&self) {
        self.1.take();
    }
}

/// The board's corner in the window, told as the board is placed, before what is on it.
pub type Origin = Rc<Cell<Point<Pixels>>>;

/// Where the exact corner of a text is on the board, from its exact size.
type Corner = Box<dyn Fn(Size<Pixels>) -> Point<Pixels>>;

/// Where the texts a [`crate::render::Scaled`] holds are.
pub struct Placing {
    board: Origin,
    held: Texts,
}

enum Texts {
    Body {
        /// The body's exact corner, on the board.
        at: Point<Pixels>,
        places: Places,
        /// The body at zoom 1, to be laid out and never drawn.
        first: Option<AnyElement>,
        /// What the picture of the body is kept within, when `first` is to note it.
        budget: Option<Rc<Budget>>,
    },
    One(Corner),
}

impl Placing {
    /// The body of a card whose exact corner is `at` on the `board`, and `first` the same at zoom
    /// 1 when its `places` are new, which notes what it shows when there is a `budget` for it.
    pub fn body(
        board: Origin,
        at: Point<Pixels>,
        places: Places,
        first: Option<AnyElement>,
        budget: Option<Rc<Budget>>,
    ) -> Self {
        let held = Texts::Body {
            at,
            places,
            first,
            budget,
        };
        Self { board, held }
    }

    /// One text, its corner on the `board` as `corner` works it out from its size.
    pub fn of(board: Origin, corner: impl Fn(Size<Pixels>) -> Point<Pixels> + 'static) -> Self {
        let held = Texts::One(Box::new(corner));
        Self { board, held }
    }

    /// Lays out the body at zoom 1, among the elements around: in their fonts.
    pub fn request_layout(&mut self, window: &mut Window, cx: &mut App) {
        if let Texts::Body {
            first: Some(first), ..
        } = &mut self.held
        {
            let any = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
            window.with_element_namespace("first", |window| first.layout_as_root(any, window, cx));
        }
    }

    /// Runs `prepaint`, which places what is laid out at `zoom`, its texts at their exact places.
    pub fn prepaint(
        self,
        zoom: f32,
        window: &mut Window,
        cx: &mut App,
        prepaint: impl FnOnce(&mut Window, &mut App),
    ) {
        let board = self.board.get();
        let (at, places, first, budget) = match self.held {
            Texts::One(corner) => {
                let corner = Box::new(move |size| board + corner(size));
                within(Holding::One(corner), || prepaint(window, cx));
                return;
            }
            Texts::Body {
                at,
                places,
                first,
                budget,
            } => (board + at, places, first, budget),
        };
        let fresh = first.is_some();
        if let Some(mut first) = first {
            let (noted, picture) = window.with_element_namespace("first", |window| {
                note(&mut first, budget.is_some(), window, cx)
            });
            *places.0.borrow_mut() = Some(noted.into());
            if let (Some(picture), Some(budget)) = (picture, budget) {
                *places.1.borrow_mut() = picture.done(&budget).map(Rc::new);
            }
        }
        let Some(kept) = places.0.borrow().clone() else {
            prepaint(window, cx);
            return;
        };
        let holding = Holding::Following(Following {
            places: kept,
            next: 0,
            at,
            zoom,
            slack: FREE,
            lost: false,
        });
        let (_, followed) = within(holding, || prepaint(window, cx));
        // The body is no more the one laid out at zoom 1: it is again at the next frame, unless it
        // just was.
        if let Holding::Following(followed) = followed
            && (followed.lost || followed.next != followed.places.len())
        {
            *places.0.borrow_mut() = None;
            if !fresh {
                window.request_animation_frame();
            }
        }
    }
}

/// Places `first`, a body laid out at zoom 1: where what it holds is, and what it shows when that
/// is `pictured`.
fn note(
    first: &mut AnyElement,
    pictured: bool,
    window: &mut Window,
    cx: &mut App,
) -> (Vec<Place>, Option<Box<Drawing>>) {
    // Nothing of it stays in the window: neither what the pointer meets, nor focus.
    let noted = window.transact(|window| {
        let picture = pictured.then(Box::<Drawing>::default);
        let (_, noted) = within(Holding::Noting(Vec::new(), picture), || {
            first.prepaint_at(Point::default(), window, cx);
        });
        Err::<(), _>(noted)
    });
    match noted {
        Err(Holding::Noting(places, picture)) => (places, picture),
        _ => (Vec::new(), None),
    }
}

/// The body of a card that is not drawn, laid out at zoom 1 for its picture alone, which is kept
/// with its `places` for when the card is seen from afar.
pub struct Prepared {
    card: usize,
    first: AnyElement,
    /// The text's style on the board, in which the card would be laid out.
    style: TextStyleRefinement,
    places: Places,
    budget: Rc<Budget>,
}

impl Prepared {
    /// `first`, the body of the card of index `card`.
    pub fn new(
        card: usize,
        first: AnyElement,
        style: TextStyleRefinement,
        places: Places,
        budget: Rc<Budget>,
    ) -> Self {
        Self {
            card,
            first,
            style,
            places,
            budget,
        }
    }

    fn within<R>(
        &mut self,
        window: &mut Window,
        f: impl FnOnce(&mut AnyElement, &mut Window) -> R,
    ) -> R {
        let (first, style) = (&mut self.first, self.style.clone());
        window.with_element_namespace(("prepared", self.card), |window| {
            window.with_text_style(Some(style), |window| f(first, window))
        })
    }
}

/// The cards laid out for their picture in a frame. Empty or not, it asks for the same layout, one
/// node, and lays them out as it is placed: else gpui-fast would build all that is around it, the
/// board, again.
pub struct Making {
    cards: Vec<Prepared>,
    /// Set until it is let go of, at the end of the frame.
    under_way: Rc<Cell<bool>>,
}

impl Making {
    pub fn new(cards: Vec<Prepared>, under_way: Rc<Cell<bool>>) -> Self {
        under_way.set(!cards.is_empty());
        Self { cards, under_way }
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        self.under_way.set(false);
    }
}

impl IntoElement for Making {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Making {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (window.request_layout(Style::default(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        for card in &mut self.cards {
            let (_, picture) = card.within(window, |first, window| {
                let any = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
                first.layout_as_root(any, window, cx);
                note(first, true, window, cx)
            });
            let picture = picture.and_then(|picture| picture.done(&card.budget));
            *card.places.1.borrow_mut() = picture.map(Rc::new);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }
}

/// What the element being placed is in.
enum Holding {
    /// A body at zoom 1, whose corner is the window's, and what it shows when it is noted.
    Noting(Vec<Place>, Option<Box<Drawing>>),
    Following(Following),
    /// The corner in the window.
    One(Corner),
    /// What GPUI placed that far from its exact place.
    Moved(Point<Pixels>),
}

struct Following {
    places: Rc<[Place]>,
    next: usize,
    at: Point<Pixels>,
    zoom: f32,
    /// How far what comes next may be from where it was laid out, down.
    slack: f32,
    lost: bool,
}

impl Following {
    /// The exact corner of `what`, the next one, laid out at `laid`.
    fn place(&mut self, what: What, laid: Point<Pixels>, slack: f32) -> Point<Pixels> {
        let place = self.places.get(self.next).copied();
        self.next += 1;
        let Some(place) = place.filter(|place| place.what.is(what, self.zoom)) else {
            self.lost = true;
            return laid;
        };
        if self.lost {
            return laid;
        }
        near(self.at + place.at * self.zoom, laid, slack)
    }
}

/// `exact`, or as near as it may be to where GPUI laid it out: `slack` pixels down.
fn near(exact: Point<Pixels>, laid: Point<Pixels>, slack: f32) -> Point<Pixels> {
    let (x, y) = (f32::from(exact.x - laid.x), f32::from(exact.y - laid.y));
    let x = if x.abs() <= SLACK { x } else { 0. };
    laid + point(px(x), px(y.clamp(-slack, slack)))
}

thread_local! {
    /// What is being placed, the innermost last.
    static HELD: RefCell<Vec<Holding>> = const { RefCell::new(Vec::new()) };
}

/// Runs `place` with what it places in `holding`, given back with what it came to.
fn within<R>(holding: Holding, place: impl FnOnce() -> R) -> (R, Holding) {
    HELD.with_borrow_mut(|held| held.push(holding));
    let placed = place();
    let holding = HELD.with_borrow_mut(Vec::pop);
    (placed, holding.expect("what is held is let go once"))
}

/// Where a text of `bytes` bytes is, laid out by GPUI at `laid` and exactly `exact` large.
pub fn text(laid: Bounds<Pixels>, bytes: usize, exact: Size<Pixels>) -> Bounds<Pixels> {
    let moved = |origin| Bounds {
        origin,
        size: laid.size,
    };
    HELD.with_borrow_mut(|held| match held.last_mut() {
        None => laid,
        Some(Holding::Noting(places, _)) => {
            let (at, what) = (laid.origin, What::Text(bytes));
            places.push(Place { at, what });
            laid
        }
        Some(Holding::Following(following)) => {
            let slack = following.slack.min(SLACK);
            moved(following.place(What::Text(bytes), laid.origin, slack))
        }
        Some(Holding::One(corner)) => {
            let at = corner(exact);
            let slack = px(SLACK);
            let across = laid.left() - slack..=laid.right() + slack;
            match across.contains(&at.x) && (at.y - laid.top()).abs() <= slack {
                // Its lines are centred, where they are, in its own width.
                true => Bounds::new(at, exact),
                false => laid,
            }
        }
        Some(Holding::Moved(by)) => moved(laid.origin + *by),
    })
}

/// Runs `note` on the picture of the body being laid out at zoom 1, if one is noted.
pub fn noting(note: impl FnOnce(&mut Drawing)) {
    HELD.with_borrow_mut(|held| {
        let mut around = held.iter_mut().rev();
        // A piece of a text placed word by word is in the body as its text is.
        let body = around.find(|holding| !matches!(holding, Holding::Moved(_)));
        if let Some(Holding::Noting(_, Some(picture))) = body {
            note(picture);
        }
    });
}

/// The same, of what GPUI placed at `laid`, given where it is exactly.
pub fn noting_at(laid: Bounds<Pixels>, note: impl FnOnce(Bounds<Pixels>, &mut Drawing)) {
    let by = HELD.with_borrow(|held| match held.last() {
        Some(Holding::Moved(by)) => *by,
        _ => Point::default(),
    });
    let at = Bounds::new(laid.origin + by, laid.size);
    noting(|picture| note(at, picture));
}

/// A child of a box, as large as it, that has `note` note it where it is, and draws nothing.
pub fn noted(note: impl FnOnce(Bounds<Pixels>, &mut Drawing) + 'static) -> impl IntoElement {
    canvas(move |bounds, _, _| noting_at(bounds, note), |_, _, _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// Where a block laid out at `laid` is, exactly.
fn block(laid: Bounds<Pixels>) -> Point<Pixels> {
    HELD.with_borrow_mut(|held| match held.last_mut() {
        Some(Holding::Noting(places, _)) => {
            let (at, what) = (laid.origin, What::Block(laid.size.height));
            places.push(Place { at, what });
            laid.origin
        }
        Some(Holding::Following(following)) => {
            let slack = following.slack;
            following.place(What::Block(laid.size.height), laid.origin, slack)
        }
        Some(Holding::One(_) | Holding::Moved(_)) | None => laid.origin,
    })
}

/// The box of a block laid out at `laid`, exactly: as high as it is at zoom 1 times the zoom, not
/// as its rows, each rounded, add up to.
fn outline(laid: Bounds<Pixels>) -> Bounds<Pixels> {
    let high = HELD.with_borrow(|held| match held.last() {
        Some(Holding::Following(following)) => match following.places.get(following.next)?.what {
            What::Block(high) => Some(high * following.zoom),
            What::Text(_) => None,
        },
        _ => None,
    });
    let origin = block(laid);
    let lost = HELD.with_borrow(|held| match held.last() {
        Some(Holding::Following(following)) => following.lost,
        _ => false,
    });
    let high = high.filter(|_| !lost).unwrap_or(laid.size.height);
    Bounds::new(origin, size(laid.size.width, high))
}

/// The background and the border of a block whose rows are [`held`], a child of it as large as it:
/// where the rows are, which the block itself, rounded row after row, is not. With a border, it
/// covers the room the block's own takes, one pixel.
pub fn outlined(fill: Hsla, line: Option<Hsla>, radius: Pixels) -> impl IntoElement {
    let around = if line.is_some() { 1. } else { 0. };
    canvas(
        |bounds, window, _| window.pixel_snap_bounds(outline(bounds)),
        move |_, bounds, window, _| {
            window.paint_quad(quad(
                bounds,
                Corners::all(radius),
                fill,
                Edges::all(px(around)),
                line.unwrap_or(transparent_black()),
                BorderStyle::Solid,
            ));
        },
    )
    .absolute()
    .inset(px(-around))
}

/// Places the pieces of a text laid out word by word at `laid`: `piece` is given where the text
/// is, exactly, and places each with [`piece`].
pub fn pieces(laid: Bounds<Pixels>, place: impl FnOnce(Point<Pixels>)) {
    place(block(laid));
}

/// Places at `exact` what `place` places there to the pixel, its texts where they are. Out of a
/// card's body, to the pixel alone.
pub fn piece(exact: Point<Pixels>, window: &mut Window, place: impl FnOnce(&mut Window)) {
    if HELD.with_borrow(Vec::is_empty) {
        place(window);
        return;
    }
    let by = exact - window.pixel_snap_point(exact);
    within(Holding::Moved(by), || place(window));
}

/// How far down what a body holds may be from where GPUI laid it out, set to `slack` at most;
/// what it was.
fn tighten(slack: Option<f32>) -> Option<f32> {
    HELD.with_borrow_mut(|held| match (held.last_mut(), slack) {
        (Some(Holding::Following(following)), Some(slack)) => {
            let before = following.slack;
            following.slack = before.min(slack);
            Some(before)
        }
        _ => None,
    })
}

/// Gives back what [`tighten`] changed.
fn loosen(before: Option<f32>) {
    HELD.with_borrow_mut(|held| {
        if let (Some(Holding::Following(following)), Some(before)) = (held.last_mut(), before) {
            following.slack = before;
        }
    });
}

/// A block of a card's body, moved by whole pixels to its place: laid out as its child alone.
pub struct Held {
    child: AnyElement,
    slack: Option<f32>,
}

/// `child`, a block of a card's body, or a part of one that repeats down it.
pub fn held(child: impl IntoElement) -> Held {
    Held {
        child: child.into_any_element(),
        slack: None,
    }
}

impl Held {
    /// What it holds stays within `slack` pixels of where it was laid out in it, down.
    pub fn tight(mut self, slack: f32) -> Self {
        self.slack = Some(slack);
        self
    }
}

impl IntoElement for Held {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Held {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let by = window.pixel_snap_point(block(bounds) - bounds.origin);
        let before = tighten(self.slack);
        window.with_element_offset(by, |window| {
            self.child.prepaint(window, cx);
        });
        loosen(before);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{FREE, Following, What, near};
    use gpui_kit::{Pixels, Point, point, px};
    use std::rc::Rc;

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    #[test]
    fn a_text_is_at_its_exact_place_unless_it_was_scrolled_or_would_leave_its_box() {
        let laid = at(100., 50.);
        assert_eq!(near(at(101.3, 48.4), laid, 3.), at(101.3, 48.4));
        // Scrolled across; and further down than its box lets it.
        assert_eq!(near(at(160., 50.5), laid, 3.), at(100., 50.5));
        assert_eq!(near(at(100., 58.), laid, 3.), at(100., 53.));
    }

    #[test]
    fn a_body_that_changed_is_left_where_it_is_laid_out() {
        let place = |x, y, what| super::Place { at: at(x, y), what };
        let mut following = Following {
            places: Rc::from([
                place(20., 16., What::Text(5)),
                place(20., 50., What::Block(px(100.))),
                place(20., 160., What::Text(7)),
            ]),
            next: 0,
            at: at(10., 10.),
            zoom: 1.5,
            slack: FREE,
            lost: false,
        };
        let found = following.place(What::Text(5), at(40., 34.), 6.);
        assert_eq!((found, following.lost), (at(40., 34.), false));
        // An image came, or a diagram: what is below it is not where it was.
        let found = following.place(What::Block(px(400.)), at(41., 84.), 6.);
        assert_eq!((found, following.lost), (at(41., 84.), true));
        let found = following.place(What::Text(7), at(41., 500.), 6.);
        assert_eq!(found, at(41., 500.));
    }
}
