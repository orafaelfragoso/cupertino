//! The Displays pane draws the displays where they lie against each other once there is more than one, and a display
//! let go in the drawing moves that display.

use cupertino_settings::controls::{Control, Placed, Value};
use cupertino_settings::live::{Live, Monitor, Reading};
use cupertino_settings::pane_more::{arrangement_row, change, More};
use cupertino_settings::panes::{Call, Effect};
use cupertino_settings::settings::{Paths, Settings};

fn monitor(
    title: &str,
    connector: Option<&str>,
    position: (i32, i32),
    logical: (u32, u32),
) -> Monitor {
    Monitor {
        title: title.to_owned(),
        mode: (logical.0 * 2, logical.1 * 2),
        refresh_mhz: Some(60_000),
        scale: 2.0,
        connector: connector.map(str::to_owned),
        physical_mm: None,
        logical: Some(logical),
        rotated: false,
        position: Some(position),
        refresh_rates: Vec::new(),
    }
}

fn two() -> Vec<Monitor> {
    vec![
        monitor("Built-in", Some("eDP-1"), (0, 0), (1512, 982)),
        monitor("Studio", Some("DP-1"), (1512, 0), (2560, 1440)),
    ]
}

#[test]
fn arrangement_shows_every_display_in_place_with_the_first_showing_the_menu_bar() {
    let row = arrangement_row(&two()).expect("two displays are arranged");
    assert_eq!(
        row.control,
        Control::Arrangement {
            displays: vec![
                Placed {
                    title: "Built-in".into(),
                    at: (0, 0),
                    size: (1512, 982),
                    main: true,
                    movable: true,
                },
                Placed {
                    title: "Studio".into(),
                    at: (1512, 0),
                    size: (2560, 1440),
                    main: false,
                    movable: true,
                },
            ],
        }
    );
    // one display has nothing to arrange; a display with no place yet leaves the drawing out
    assert_eq!(arrangement_row(&two()[..1]), None);
    let mut unplaced = two();
    unplaced[1].position = None;
    assert_eq!(arrangement_row(&unplaced), None);
}

#[test]
fn arrangement_moves_the_display_let_go_by_its_connector() {
    let live = Live {
        displays: Reading::Ready(two()),
        ..Live::default()
    };
    let mut settings = Settings::load(&Paths::default(), 982.0).unwrap();
    let place = Value::Place {
        index: 1,
        x: -2560,
        y: 0,
    };
    assert_eq!(
        change(More::Arrangement, place, &mut settings, &live),
        vec![Effect::Service(Call::SetDisplayPosition {
            connector: "DP-1".into(),
            x: -2560,
            y: 0,
        })]
    );
    // a display that is no longer there, or another kind of value, moves nothing
    let gone = Value::Place {
        index: 5,
        x: 0,
        y: 0,
    };
    assert!(change(More::Arrangement, gone, &mut settings, &live).is_empty());
    assert!(change(More::Arrangement, Value::Index(0), &mut settings, &live).is_empty());
}
