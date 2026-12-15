//! The arrangement of displays, as the displays settings show it: each display a rectangle in proportion to its size,
//! where it lies against the others, that the pointer drags to a new place. While it is dragged it follows the
//! pointer, with an outline where it would come to rest; let go, it rests there and the place is reported. Where a
//! display may rest is the application's ([`DisplayArrangement::snap`]): the control only shows it.

use crate::look;
use cupertino_geometry::{Point, Rect, Size};
use cupertino_theme::ui::{Color, ColorRole, StateVariant};
use cupertino_ui_core::layout::{Constraints, ContainerKind, LayoutSpec, Measured, SizeSpec};
use cupertino_ui_core::platform::{MouseButton, PointerEvent};
use cupertino_ui_core::{
    Change, Event, EventCx, MeasureCx, PaintCx, Propagation, Role, SemanticsCx, Widget,
};
use cupertino_ui_text::{AttributedText, ParagraphStyle, TextAlign, TextStyle};

/// One display of an arrangement.
#[derive(Clone, Debug, PartialEq)]
pub struct ArrangedDisplay {
    /// Its name, drawn on it.
    pub name: String,
    /// Where it lies in the desktop, in points.
    pub frame: Rect,
    /// Whether it shows the menu bar: drawn with a bar along its top.
    pub main: bool,
    /// Whether the pointer may move it.
    pub movable: bool,
}

/// Where the display at an index, dragged to a frame in the desktop's points, comes to rest: its top-left corner. The
/// third value is how near, in desktop points, an edge or centre is for the display to line up with it.
pub type ArrangementSnap = Box<dyn Fn(usize, Rect, f64) -> Point>;

/// The arrangement. `label` is what assistive technology reads.
pub struct DisplayArrangement<M> {
    pub label: String,
    pub displays: Vec<ArrangedDisplay>,
    /// The height of the area the displays are drawn in.
    pub height: f64,
    pub enabled: bool,
    /// Where a dragged display comes to rest, asked while it is dragged and when it is let go.
    pub snap: ArrangementSnap,
    /// A display was let go at a new place: its index and its top-left corner in the desktop's points.
    pub on_move: Option<Box<dyn Fn(usize, Point) -> M>>,
}

/// A display being dragged: which one, where the pointer took hold of it against its top-left corner, where that
/// corner is now, in the control's coordinates, and whether the pointer has moved since the press: a press that is let
/// go where it was moves nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    index: usize,
    grip: Point,
    at: Point,
    moved: bool,
}

#[derive(Default)]
pub struct ArrangementState {
    drag: Option<Drag>,
    /// A display let go and reported, at the desktop place it rests at, until the application's arrangement changes:
    /// it does not jump back while the change is made.
    resting: Option<(usize, Point)>,
}

/// The space kept free around the displays, in points of the control.
const MARGIN: f64 = 16.0;
/// The largest share of a desktop point a point of the control stands for: small desktops are not drawn huge.
const MAX_SCALE: f64 = 0.12;
/// How far, in points of the control, a dragged display lines up with an edge or centre of the one beside it.
const ALIGN_WITHIN: f64 = 6.0;
/// The corners of a display.
const RADIUS: f64 = 3.0;
/// The menu bar of the main display: its height, in points of the control.
const MENU_BAR: f64 = 4.0;
/// The outlines: of a display, of the one dragged and of the place it would rest at.
const OUTLINE: f64 = 1.0;
const HELD_OUTLINE: f64 = 2.0;
const NAME_SIZE: f32 = 11.0;
/// A display's fill, the blue of a desktop picture.
const DISPLAY_FILL: [u8; 3] = [40, 110, 200];
/// How opaque the fill of the place a dragged display would rest at is.
const REST_SHARE: f32 = 0.25;

impl<M> DisplayArrangement<M> {
    /// The frames to draw: the application's, with a display let go at the place it rests at.
    fn frames(&self, state: &ArrangementState) -> Vec<Rect> {
        self.displays
            .iter()
            .enumerate()
            .map(|(i, d)| match state.resting {
                Some((r, at)) if r == i => Rect::new(at.x, at.y, d.frame.width(), d.frame.height()),
                _ => d.frame,
            })
            .collect()
    }

    /// How desktop points map onto the control `size` large: the scale and the offset of the desktop's origin. The
    /// displays fill the control, centred, with [`MARGIN`] free; the map comes from the application's frames, so it
    /// keeps still while a display is dragged.
    fn map(&self, size: Size) -> (f64, Point) {
        let Some(extent) = self
            .displays
            .iter()
            .map(|d| d.frame)
            .reduce(|a, b| a.union(&b))
        else {
            return (MAX_SCALE, Point::new(0.0, 0.0));
        };
        let room = Size::new(
            (size.width - 2.0 * MARGIN).max(1.0),
            (size.height - 2.0 * MARGIN).max(1.0),
        );
        let scale = (room.width / extent.width().max(1.0))
            .min(room.height / extent.height().max(1.0))
            .min(MAX_SCALE);
        let offset = Point::new(
            (size.width - extent.width() * scale) / 2.0 - extent.min_x() * scale,
            (size.height - extent.height() * scale) / 2.0 - extent.min_y() * scale,
        );
        (scale, offset)
    }

    /// `frame` of the desktop in the control's coordinates.
    fn shown(frame: Rect, (scale, offset): (f64, Point)) -> Rect {
        Rect::new(
            offset.x + frame.min_x() * scale,
            offset.y + frame.min_y() * scale,
            frame.width() * scale,
            frame.height() * scale,
        )
    }

    /// Where the dragged display's frame lies in the desktop, and where it would come to rest.
    fn dragged(&self, drag: &Drag, map: (f64, Point)) -> Option<(Rect, Point)> {
        let (scale, offset) = map;
        let display = self.displays.get(drag.index)?;
        let frame = Rect::new(
            (drag.at.x - offset.x) / scale,
            (drag.at.y - offset.y) / scale,
            display.frame.width(),
            display.frame.height(),
        );
        Some((frame, (self.snap)(drag.index, frame, ALIGN_WITHIN / scale)))
    }

    fn let_go(&self, state: &mut ArrangementState, size: Size, cx: &mut EventCx<'_, M>) {
        let Some(drag) = state.drag.take() else {
            return;
        };
        cx.request_paint();
        if !drag.moved {
            return;
        }
        let Some((_, rest)) = self.dragged(&drag, self.map(size)) else {
            return;
        };
        let Some(display) = self.displays.get(drag.index) else {
            return;
        };
        if rest == Point::new(display.frame.min_x(), display.frame.min_y()) {
            return;
        }
        state.resting = Some((drag.index, rest));
        if let Some(on_move) = &self.on_move {
            cx.emit(on_move(drag.index, rest));
        }
    }

    fn paint_display(
        &self,
        cx: &mut PaintCx<'_>,
        display: &ArrangedDisplay,
        rect: Rect,
        held: bool,
    ) {
        let theme = cx.env().theme.clone();
        let [r, g, b] = DISPLAY_FILL;
        look::fill(cx, rect, RADIUS, Some(Color::from_rgba8([r, g, b, 255])));
        let white = Some(Color::from_rgba8([255, 255, 255, 255]));
        if display.main {
            let bar = Rect::new(
                rect.min_x(),
                rect.min_y(),
                rect.width(),
                MENU_BAR.min(rect.height()),
            );
            look::fill(cx, bar, RADIUS.min(MENU_BAR / 2.0), look::faded(white, 0.9));
        }
        let (outline, width) = if held {
            (
                theme
                    .colors
                    .get(ColorRole::KeyboardFocusIndicator, StateVariant::NORMAL),
                HELD_OUTLINE,
            )
        } else {
            (look::faded(white, 0.85), OUTLINE)
        };
        look::stroke(cx, rect, RADIUS, width, outline);
        let paragraph = cx.env().text.paragraph(
            &AttributedText::plain(&display.name, TextStyle::new(NAME_SIZE)),
            &ParagraphStyle {
                align: TextAlign::Start,
                ..ParagraphStyle::default()
            },
        );
        if let Ok(paragraph) = paragraph {
            let layout = look::one_line(&paragraph, (rect.width() - 8.0).max(0.0));
            let size = layout.size();
            if size.height <= rect.height() - MENU_BAR {
                let at = Point::new(
                    rect.center().x - size.width / 2.0,
                    rect.center().y - size.height / 2.0,
                );
                look::glyphs(cx, &layout, at, white);
            }
        }
    }
}

impl<M: 'static> Widget<M> for DisplayArrangement<M> {
    type State = ArrangementState;

    fn layout(&self) -> LayoutSpec {
        LayoutSpec {
            width: SizeSpec::Fill,
            ..LayoutSpec::new(ContainerKind::Leaf)
        }
    }

    fn state(&self) -> ArrangementState {
        ArrangementState::default()
    }

    fn update(&self, old: &Self, state: &mut ArrangementState) -> Change {
        if self.displays != old.displays {
            // the application's arrangement changed: the display let go is where it says now
            state.resting = None;
            if state
                .drag
                .is_some_and(|d| self.displays.get(d.index).is_none_or(|n| !n.movable))
            {
                state.drag = None;
            }
        }
        if self.height != old.height {
            Change::Layout
        } else if self.displays != old.displays || self.enabled != old.enabled {
            Change::Paint
        } else {
            Change::None
        }
    }

    fn measure(
        &self,
        _: &ArrangementState,
        constraints: Constraints,
        _: &mut MeasureCx<'_>,
    ) -> Measured {
        Measured {
            size: Size::new(constraints.width.ideal().max(2.0 * MARGIN), self.height),
            baseline: None,
        }
    }

    fn event(
        &self,
        state: &mut ArrangementState,
        event: &Event,
        cx: &mut EventCx<'_, M>,
    ) -> Propagation {
        let Some(bounds) = cx.bounds() else {
            return Propagation::Continue;
        };
        let local = |p: Point| Point::new(p.x - bounds.min_x(), p.y - bounds.min_y());
        match *event {
            Event::Pointer(
                PointerEvent::Button {
                    position,
                    button: MouseButton::Left,
                    pressed: true,
                    ..
                },
                _,
            ) if self.enabled && cx.node() == cx.target() => {
                let at = local(position);
                let map = self.map(bounds.size);
                let frames = self.frames(state);
                // the one drawn last lies on top
                let hit =
                    frames.iter().enumerate().rev().find(|(i, f)| {
                        self.displays[*i].movable && Self::shown(**f, map).contains(at)
                    });
                let Some((index, frame)) = hit else {
                    return Propagation::Continue;
                };
                let corner = Self::shown(*frame, map);
                let corner = Point::new(corner.min_x(), corner.min_y());
                state.drag = Some(Drag {
                    index,
                    grip: Point::new(at.x - corner.x, at.y - corner.y),
                    at: corner,
                    moved: false,
                });
                state.resting = None;
                cx.capture_pointer();
                cx.request_paint();
                Propagation::Stop
            }
            Event::Pointer(PointerEvent::Motion { position }, _) if state.drag.is_some() => {
                if let Some(drag) = &mut state.drag {
                    let at = local(position);
                    let to = Point::new(at.x - drag.grip.x, at.y - drag.grip.y);
                    drag.moved |= to != drag.at;
                    drag.at = to;
                }
                cx.request_paint();
                Propagation::Stop
            }
            Event::Pointer(PointerEvent::Button { pressed: false, .. }, _)
                if state.drag.is_some() =>
            {
                cx.release_pointer();
                self.let_go(state, bounds.size, cx);
                Propagation::Stop
            }
            Event::Cancel if state.drag.is_some() => {
                state.drag = None;
                cx.request_paint();
                Propagation::Continue
            }
            _ => Propagation::Continue,
        }
    }

    fn paint(&self, state: &ArrangementState, cx: &mut PaintCx<'_>) {
        let size = cx.size();
        let map = self.map(size);
        let frames = self.frames(state);
        let held = state
            .drag
            .filter(|d| d.moved)
            .and_then(|d| Some((d, self.dragged(&d, map)?)));
        for (i, display) in self.displays.iter().enumerate() {
            if held.is_some_and(|(d, _)| d.index == i) {
                continue;
            }
            self.paint_display(cx, display, Self::shown(frames[i], map), false);
        }
        // the dragged display over the others, and the place it would rest at under it
        if let Some((drag, (frame, rest))) = held {
            let rest = Self::shown(
                Rect::new(rest.x, rest.y, frame.width(), frame.height()),
                map,
            );
            let accent = cx
                .env()
                .theme
                .colors
                .get(ColorRole::KeyboardFocusIndicator, StateVariant::NORMAL);
            look::fill(cx, rest, RADIUS, look::faded(accent, REST_SHARE));
            look::stroke(cx, rest, RADIUS, OUTLINE, accent);
            let shown = Rect::new(drag.at.x, drag.at.y, rest.width(), rest.height());
            self.paint_display(cx, &self.displays[drag.index], shown, true);
        }
    }

    fn semantics(&self, _: &ArrangementState, cx: &mut SemanticsCx<'_>) {
        cx.role(Role::Group);
        cx.name(self.label.clone());
        let places: Vec<String> = self
            .displays
            .iter()
            .map(|d| {
                format!(
                    "{} at {}, {}, {} by {}",
                    d.name,
                    d.frame.min_x(),
                    d.frame.min_y(),
                    d.frame.width(),
                    d.frame.height()
                )
            })
            .collect();
        cx.describe_content(places.join("; "));
    }
}
