//! The display arrangement: a display the pointer drags rests where the application's snap puts it, and is reported
//! there once when let go; a display that may not move, a press beside the displays and a press let go where it was
//! report nothing.

use crate::support;

use cupertino_geometry::{Insets, Point, Rect};
use cupertino_ui_controls::{ArrangedDisplay, DisplayArrangement, Stack};
use cupertino_ui_core::layout::{Align, Axis};
use cupertino_ui_core::platform::{Mods, MouseButton};
use cupertino_ui_core::{Element, Role};
use support::{Scene, View};

#[derive(Clone, Debug, PartialEq)]
enum Msg {
    Moved(usize, Point),
}

#[derive(Default)]
struct State {
    frames: Vec<Rect>,
    reports: Vec<Msg>,
}

struct Arrangement;

const MAIN: Rect = Rect::new(0.0, 0.0, 1920.0, 1080.0);
const SIDE: Rect = Rect::new(1920.0, 0.0, 1280.0, 800.0);

impl Scene for Arrangement {
    type State = State;
    type Msg = Msg;

    fn state() -> State {
        State {
            frames: vec![MAIN, SIDE],
            reports: Vec::new(),
        }
    }

    fn update(state: &mut State, message: Msg) {
        let Msg::Moved(i, at) = message.clone();
        state.frames[i].origin = at;
        state.reports.push(message);
    }

    fn view(state: &State) -> Element<Msg> {
        let displays = state
            .frames
            .iter()
            .enumerate()
            .map(|(i, frame)| ArrangedDisplay {
                name: if i == 0 { "Built-in" } else { "Side" }.into(),
                frame: *frame,
                main: i == 0,
                movable: i == 1,
            })
            .collect();
        Element::new(Stack {
            axis: Axis::Vertical,
            padding: Insets::uniform(20.0),
            spacing: 0.0,
            align: Align::Stretch,
            children: vec![Element::new(DisplayArrangement {
                label: "Arrangement".into(),
                displays,
                height: 200.0,
                enabled: true,
                // wherever it is dragged, it rests under the main display, at the column it was dragged to
                snap: Box::new(|_, frame: Rect, _| Point::new(frame.min_x().round(), 1080.0)),
                on_move: Some(Box::new(Msg::Moved)),
            })],
        })
    }
}

#[test]
fn a_dragged_display_rests_where_the_snap_puts_it_and_is_reported_once() {
    let mut view = View::<Arrangement>::open();
    let bounds = view.bounds_of(Role::Group, "Arrangement");
    // the side display is the right part of the drawing; the main one the left
    let side = Point::new(bounds.max_x() - 40.0, bounds.center().y - 10.0);
    let main = Point::new(bounds.min_x() + 40.0, bounds.center().y);

    // a press let go where it was, the display that may not move and the space beside the displays move nothing
    view.click(side, Mods::NONE);
    view.press(main, MouseButton::Left, Mods::NONE);
    view.move_to(Point::new(main.x + 30.0, main.y + 30.0));
    view.release(Point::new(main.x + 30.0, main.y + 30.0), MouseButton::Left);
    view.click(
        Point::new(bounds.min_x() + 2.0, bounds.min_y() + 2.0),
        Mods::NONE,
    );
    assert!(
        view.state().reports.is_empty(),
        "{:?}",
        view.state().reports
    );

    let to = Point::new(side.x - 60.0, side.y + 20.0);
    view.press(side, MouseButton::Left, Mods::NONE);
    view.move_to(Point::new(side.x - 30.0, side.y + 10.0));
    view.move_to(to);
    view.release(to, MouseButton::Left);
    let reports = view.state().reports.clone();
    let [Msg::Moved(index, at)] = reports.as_slice() else {
        panic!("one move, got {reports:?}");
    };
    assert_eq!(*index, 1);
    assert_eq!(at.y, 1080.0, "it rests where the snap puts it");
    assert!(
        at.x < SIDE.min_x(),
        "dragged left, it lies further left: {at:?}"
    );
}
