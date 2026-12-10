//! Fingers as a mouse and a trackpad, so a desktop app's controls work as they do with a mouse.
//!
//! egui turns on drag-to-scroll in every scroll area the moment it sees one touch event
//! (`DragScroll::OnTouch`), and from then on a drag that starts on a control that doesn't sense
//! drags in egui's own way (the Craft framework's sliders, scrubbers and canvases hit-test
//! themselves) scrolls the panel instead of moving the control. So touch events never reach egui:
//!
//! | Fingers | Becomes | So that |
//! |---|---|---|
//! | one | the mouse (egui-winit's own pointer events for the first finger) | sliders, buttons, drags and canvases work as on the desktop |
//! | two, moving together | a trackpad scroll (`MouseWheel`) | panels, lists and pages scroll |
//! | two, pinching | `Zoom` | photos, pages and the 3D view zoom |
//!
//! When a second finger lands, the first finger's press is let go away from any control (so it
//! clicks nothing), and the pointer stays quiet until every finger is up.

use std::collections::BTreeMap;

use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, RawInput, TouchPhase, Vec2};

/// Where a let-go press goes so that it lands on no control.
const NOWHERE: Pos2 = Pos2::new(-100_000.0, -100_000.0);

#[derive(Default)]
pub struct Gestures {
    fingers: BTreeMap<u64, Pos2>,
    /// Two-finger gesture under way: the fingers' centre and spread last frame.
    two: Option<(Pos2, f32)>,
    /// The pointer stays quiet until every finger is up.
    quiet: bool,
}

fn centre_and_spread(fingers: &BTreeMap<u64, Pos2>) -> (Pos2, f32) {
    let n = fingers.len().max(1) as f32;
    let sum = fingers.values().fold(Vec2::ZERO, |acc, p| acc + p.to_vec2());
    let centre = (sum / n).to_pos2();
    let spread = fingers.values().map(|p| p.distance(centre)).sum::<f32>() / n;
    (centre, spread)
}

impl Gestures {
    /// Rewrites this frame's input: touch events out, scroll and zoom in for two fingers.
    pub fn translate(&mut self, raw: &mut RawInput) {
        // Fingers carry no keyboard modifiers.
        let modifiers = Modifiers::NONE;
        let mut out = Vec::with_capacity(raw.events.len());
        for event in std::mem::take(&mut raw.events) {
            match event {
                Event::Touch { id, phase, pos, .. } => {
                    match phase {
                        TouchPhase::Start | TouchPhase::Move => {
                            self.fingers.insert(id.0, pos);
                        }
                        TouchPhase::End | TouchPhase::Cancel => {
                            self.fingers.remove(&id.0);
                        }
                    }
                    self.two_fingers(&mut out, modifiers);
                }
                Event::PointerMoved(_) | Event::PointerButton { .. } | Event::PointerGone if self.quiet => {}
                other => out.push(other),
            }
        }
        raw.events = out;
    }

    fn two_fingers(&mut self, out: &mut Vec<Event>, modifiers: Modifiers) {
        if self.fingers.len() < 2 {
            self.two = None;
            if self.fingers.is_empty() {
                self.quiet = false;
            }
            return;
        }
        let (centre, spread) = centre_and_spread(&self.fingers);
        match self.two {
            None => {
                if !self.quiet {
                    // Let go of the first finger's press where no control is, then go quiet.
                    out.push(Event::PointerMoved(NOWHERE));
                    out.push(Event::PointerButton { pos: NOWHERE, button: egui::PointerButton::Primary, pressed: false, modifiers });
                    out.push(Event::PointerGone);
                    self.quiet = true;
                }
            }
            Some((last_centre, last_spread)) => {
                let delta = centre - last_centre;
                if delta != Vec2::ZERO {
                    out.push(Event::MouseWheel {
                        unit: MouseWheelUnit::Point,
                        delta,
                        phase: TouchPhase::Move,
                        source: MouseWheelSource::Trackpad,
                        modifiers,
                    });
                }
                if last_spread > 1.0 && spread > 1.0 {
                    let factor = spread / last_spread;
                    if (factor - 1.0).abs() > 0.002 {
                        out.push(Event::Zoom(factor));
                    }
                }
            }
        }
        self.two = Some((centre, spread));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(id: u64, phase: TouchPhase, x: f32, y: f32) -> Event {
        Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos: Pos2::new(x, y), force: None }
    }

    fn frame(g: &mut Gestures, events: Vec<Event>) -> Vec<Event> {
        let mut raw = RawInput { events, ..Default::default() };
        g.translate(&mut raw);
        raw.events
    }

    #[test]
    fn one_finger_is_the_mouse_and_egui_never_sees_a_touch() {
        let mut g = Gestures::default();
        let press = Event::PointerButton { pos: Pos2::new(10.0, 10.0), button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
        let out = frame(&mut g, vec![touch(1, TouchPhase::Start, 10.0, 10.0), Event::PointerMoved(Pos2::new(10.0, 10.0)), press.clone()]);
        assert!(out.iter().all(|e| !matches!(e, Event::Touch { .. })));
        assert!(out.contains(&press), "the press reaches the app");
    }

    #[test]
    fn two_fingers_scroll_and_pinch_and_let_go_of_the_press() {
        let mut g = Gestures::default();
        frame(&mut g, vec![touch(1, TouchPhase::Start, 100.0, 100.0)]);
        let out = frame(&mut g, vec![touch(2, TouchPhase::Start, 200.0, 100.0)]);
        assert!(out.iter().any(|e| matches!(e, Event::PointerButton { pressed: false, .. })), "the first press is let go");
        // both move down: a scroll down
        let out = frame(&mut g, vec![touch(1, TouchPhase::Move, 100.0, 140.0), touch(2, TouchPhase::Move, 200.0, 140.0)]);
        assert!(out.iter().any(|e| matches!(e, Event::MouseWheel { delta, .. } if delta.y > 0.0)));
        // apart: a zoom in
        let out = frame(&mut g, vec![touch(1, TouchPhase::Move, 50.0, 140.0), touch(2, TouchPhase::Move, 250.0, 140.0)]);
        assert!(out.iter().any(|e| matches!(e, Event::Zoom(f) if *f > 1.0)));
        // the first finger's own pointer events stay out until all fingers are up
        let out = frame(&mut g, vec![Event::PointerMoved(Pos2::new(60.0, 60.0)), touch(1, TouchPhase::End, 50.0, 140.0)]);
        assert!(out.is_empty());
        frame(&mut g, vec![touch(2, TouchPhase::End, 250.0, 140.0)]);
        let out = frame(&mut g, vec![Event::PointerMoved(Pos2::new(5.0, 5.0))]);
        assert_eq!(out.len(), 1, "the pointer is back once every finger is up");
    }
}
