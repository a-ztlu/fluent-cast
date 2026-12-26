//! WinUI 3 overlay scrollbar and smooth scrolling for the Settings page.
//!
//! Wheel notches and track clicks move a target offset, and the offset on
//! screen follows it on a critically damped spring, so the page glides instead
//! of jumping a notch at a time. The scrollbar overlays the scroll area: it
//! takes no layout space, fades out when idle, and expands on hover or drag.

use std::time::{Duration, Instant};

use gpui::{
    canvas, div, point, prelude::*, px, AnyElement, Bounds, Context, DispatchPhase, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, WeakEntity, Window,
};

use super::theme::FluentTheme;
use super::{lerp_rgba, smoothstep, step_toward, FluentCastApp, Page};

/// The lane's width, and the thumb's once it has expanded. WinUI 3's
/// `ScrollBarSize` is 12; the app draws it a little thinner. The lane is the
/// right end of the scroll area's 16px side padding, so it never covers a card.
const SCROLLBAR_WIDTH: f32 = 10.0;
/// The thumb's width while idle. WinUI 3's `ScrollBarVerticalThumbMinWidth`
/// is 8; at 6 the radius below makes the idle thumb a full pill.
const THUMB_COLLAPSED_WIDTH: f32 = 6.0;
/// WinUI 3 `ScrollBarVerticalThumbMinHeight`.
const THUMB_MIN_HEIGHT: f32 = 30.0;
/// WinUI 3 `ScrollBarCornerRadius`.
const THUMB_RADIUS: f32 = 3.0;
/// WinUI 3 `ScrollBarExpandDuration` and `ScrollBarContractDuration`. The
/// fade uses it as well: its own 83ms is over before it can be seen.
const SCROLLBAR_ANIM_SECS: f32 = 0.167;
/// How long the scrollbar stays up after the last wheel notch, track click or
/// drag before it fades.
const SCROLLBAR_HIDE_DELAY: Duration = Duration::from_millis(1000);

/// Natural frequency of the spring that carries the shown offset to its
/// target, in rad/s: a wheel notch glides for about a quarter of a second.
const SPRING_OMEGA: f32 = 30.0;
/// Distance (px) and speed (px/s) under which a glide counts as finished and
/// the offset snaps to its target. Snapping this late moves it by less than a
/// pixel, which keeps idle frames from being spent on the last fraction.
const SETTLE_DISTANCE: f32 = 0.5;
const SETTLE_SPEED: f32 = 40.0;

/// Vertical smooth scrolling. Input moves `target`, and the offset on screen
/// follows it on a critically damped spring. A notch that lands mid-glide
/// adds to the glide instead of restarting it.
#[derive(Debug, Default)]
pub(super) struct SmoothScroll {
    /// Offset on screen, in px scrolled down from the top.
    current: f32,
    /// Offset asked for, in px.
    target: f32,
    /// Speed of `current`, in px/s; positive is down.
    velocity: f32,
}

impl SmoothScroll {
    /// Offset on screen, in px scrolled down from the top.
    pub fn offset(&self) -> f32 {
        self.current
    }

    /// Scrolls by `delta` px (positive is down) relative to the offset asked
    /// for so far.
    pub fn scroll_by(&mut self, delta: f32) {
        self.target = (self.target + delta).max(0.0);
    }

    /// Shows `offset` at once, as a thumb drag does: nothing is left to glide.
    pub fn jump_to(&mut self, offset: f32) {
        self.current = offset.max(0.0);
        self.target = self.current;
        self.velocity = 0.0;
    }

    /// Carries `current` toward `target` over `dt` seconds, keeping both
    /// inside `0..=max`, and returns whether it is still moving.
    pub fn step(&mut self, dt: f32, max: f32) -> bool {
        let max = max.max(0.0);
        self.target = self.target.clamp(0.0, max);
        self.current = self.current.clamp(0.0, max);
        let gap = self.current - self.target;
        if gap.abs() <= SETTLE_DISTANCE && self.velocity.abs() <= SETTLE_SPEED {
            self.current = self.target;
            self.velocity = 0.0;
            return false;
        }
        // Where a critically damped spring is after `dt` (closed form).
        let decay = (-SPRING_OMEGA * dt).exp();
        let b = self.velocity + SPRING_OMEGA * gap;
        self.current = self.target + (gap + b * dt) * decay;
        self.velocity = (self.velocity - SPRING_OMEGA * b * dt) * decay;
        true
    }
}

/// Where the scrollbar thumb sits along the track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollThumb {
    /// Distance from the top of the track, in px.
    pub top: f32,
    pub height: f32,
}

/// Thumb for a viewport of `viewport_height` px scrolled `offset` px into
/// content that scrolls at most `max_offset` px. The track is the viewport's
/// height, and the thumb's share of it is the viewport's share of the content.
/// `None` when the content fits and there is nothing to scroll.
pub fn scroll_thumb(viewport_height: f32, offset: f32, max_offset: f32) -> Option<ScrollThumb> {
    if max_offset <= 0.0 || viewport_height <= 0.0 {
        return None;
    }
    let content_height = viewport_height + max_offset;
    let height = (viewport_height * viewport_height / content_height)
        .clamp(THUMB_MIN_HEIGHT.min(viewport_height), viewport_height);
    let travel = viewport_height - height;
    let top = travel * (offset / max_offset).clamp(0.0, 1.0);
    Some(ScrollThumb { top, height })
}

/// The offset that puts the thumb's top at `thumb_top`: the inverse of
/// [`scroll_thumb`], for dragging it.
pub fn scroll_offset_for_thumb(thumb_top: f32, viewport_height: f32, max_offset: f32) -> f32 {
    let Some(thumb) = scroll_thumb(viewport_height, 0.0, max_offset) else {
        return 0.0;
    };
    let travel = viewport_height - thumb.height;
    ((thumb_top / travel).clamp(0.0, 1.0)) * max_offset
}

/// Whether the pointer at `position` is on the scrollbar lane: the right
/// `SCROLLBAR_WIDTH` px of the scroll `area`.
pub fn on_lane(position: Point<Pixels>, area: Bounds<Pixels>) -> bool {
    position.x >= area.right() - px(SCROLLBAR_WIDTH) && area.contains(&position)
}

/// What a left press does to the scrollbar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LanePress {
    /// Nothing: the press was off the lane, or the content does not scroll.
    None,
    /// The thumb was grabbed `grab` px below its top, and is dragged from
    /// there.
    Thumb { grab: f32 },
    /// The track was pressed above or below the thumb: the page scrolls by
    /// `delta` px, one viewport toward the press.
    Track { delta: f32 },
}

/// What a left press at `position` does to the scrollbar of a scroll `area`
/// that shows `offset` px of content scrolling at most `max_offset` px.
pub fn press_on_lane(
    position: Point<Pixels>,
    area: Bounds<Pixels>,
    offset: f32,
    max_offset: f32,
) -> LanePress {
    if !on_lane(position, area) {
        return LanePress::None;
    }
    let viewport_height = f32::from(area.size.height);
    let Some(thumb) = scroll_thumb(viewport_height, offset, max_offset) else {
        return LanePress::None;
    };
    let y = f32::from(position.y - area.origin.y);
    if (thumb.top..=thumb.top + thumb.height).contains(&y) {
        LanePress::Thumb {
            grab: y - thumb.top,
        }
    } else if y < thumb.top {
        LanePress::Track {
            delta: -viewport_height,
        }
    } else {
        LanePress::Track {
            delta: viewport_height,
        }
    }
}

/// What a pointer move did to a thumb drag.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DragMove {
    /// No drag was under way.
    Idle,
    /// The pointer carried the thumb to this offset, in px.
    At(f32),
    /// The drag is over: the button was found up, so its release went unseen,
    /// or there is no thumb left to drag.
    Released,
}

/// The Settings scrollbar's thumb drag, while there is one. A drag follows the
/// pointer wherever it goes, over the cards and off the window alike: only how
/// far down the scroll area the pointer is counts. It ends when the left
/// button is released, wherever that is.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct ThumbDrag(Option<f32>);

impl ThumbDrag {
    pub fn is_active(&self) -> bool {
        self.0.is_some()
    }

    /// Drags the thumb from `grab` px below its top.
    pub fn start(&mut self, grab: f32) {
        self.0 = Some(grab);
    }

    /// Moves the pointer to `position` over a scroll `area` that scrolls at
    /// most `max_offset` px, with the left button down (`pressed`) or not.
    pub fn pointer_moved(
        &mut self,
        pressed: bool,
        position: Point<Pixels>,
        area: Bounds<Pixels>,
        max_offset: f32,
    ) -> DragMove {
        let Some(grab) = self.0 else {
            return DragMove::Idle;
        };
        // Released over a window that took the pointer with it, so that the
        // scrollbar never saw the mouse-up: the drag ends at the first move.
        if !pressed {
            self.end();
            return DragMove::Released;
        }
        let viewport_height = f32::from(area.size.height);
        let Some(thumb) = scroll_thumb(viewport_height, 0.0, max_offset) else {
            // Nothing left to scroll (the window grew to fit the content), so
            // nothing left to drag.
            self.end();
            return DragMove::Released;
        };
        let y = f32::from(position.y - area.origin.y);
        let top = (y - grab).clamp(0.0, viewport_height - thumb.height);
        DragMove::At(scroll_offset_for_thumb(top, viewport_height, max_offset))
    }

    /// Ends the drag. Returns whether there was one.
    pub fn end(&mut self) -> bool {
        self.0.take().is_some()
    }

    /// Ends the drag unless it can still run: a thumb is dragged only while
    /// `page` shows in the active window. A drag that outlives either (the
    /// window was switched away mid-drag, so its release went elsewhere) ends
    /// here. Returns whether one ended.
    pub fn retain(&mut self, page: Page, window_active: bool) -> bool {
        if page == Page::Settings && window_active {
            false
        } else {
            self.end()
        }
    }
}

impl FluentCastApp {
    /// Thumb of the Settings scrollbar for the layout of the last frame.
    fn settings_scroll_thumb(&self) -> Option<ScrollThumb> {
        let offset = f32::from(self.settings_scroll.offset().y);
        scroll_thumb(
            f32::from(self.settings_scroll.bounds().size.height),
            -offset,
            f32::from(self.settings_scroll.max_offset().y),
        )
    }

    /// Largest offset the Settings content can scroll to right now.
    fn settings_scroll_max(&self) -> f32 {
        f32::from(self.settings_scroll.max_offset().y).max(0.0)
    }

    /// Puts the scroll container at `offset`, in px from the top of the content.
    fn show_settings_scroll_offset(&self, offset: f32) {
        self.settings_scroll.set_offset(point(px(0.0), px(-offset)));
    }

    /// Scrolls the Settings page by `delta` px (positive is down), gliding
    /// there unless the input is pixel-exact. Touch pans carry their own
    /// momentum, and gliding after them would only add lag.
    fn scroll_settings(&mut self, delta: f32, glide: bool, cx: &mut Context<Self>) {
        if self.open_dropdown.is_some() {
            self.close_dropdown(cx);
        }
        let max = self.settings_scroll_max();
        if glide {
            self.settings_smooth_scroll.scroll_by(delta);
        } else {
            let offset = (self.settings_smooth_scroll.offset() + delta).clamp(0.0, max);
            self.settings_smooth_scroll.jump_to(offset);
            self.show_settings_scroll_offset(offset);
        }
        self.keep_scrollbar_visible(cx);
        cx.notify();
    }

    /// Keeps the scrollbar up for a while after scrolling stops. A timer, not
    /// a frame loop: nothing is redrawn while the scrollbar simply waits.
    fn keep_scrollbar_visible(&mut self, cx: &mut Context<Self>) {
        self.scrollbar_active_until = Some(Instant::now() + SCROLLBAR_HIDE_DELAY);
        self._scrollbar_hide_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SCROLLBAR_HIDE_DELAY).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }));
    }

    /// Registers the scrollbar's pointer listeners for the frame being
    /// painted. They go on the window rather than on the lane: the lane is
    /// 10px wide, far too narrow to follow a drag across, and a drag has to
    /// keep tracking the pointer over the cards and off the window, and end
    /// on a release anywhere. The capture phase puts them ahead of every
    /// element's own listeners.
    fn listen_for_scrollbar_input(entity: &WeakEntity<Self>, window: &mut Window) {
        let entity = entity.clone();
        let on_press = entity.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, _window, cx| {
            if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                let _ = on_press.update(cx, |this, cx| this.press_scrollbar(event, cx));
            }
        });
        let on_move = entity.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _window, cx| {
            if phase == DispatchPhase::Capture {
                let _ = on_move.update(cx, |this, cx| this.move_scrollbar_pointer(event, cx));
            }
        });
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx| {
            if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                let _ = entity.update(cx, |this, cx| this.release_scrollbar(cx));
            }
        });
    }

    /// Left press on the lane: the thumb is dragged from where it was
    /// grabbed, the track pages one viewport toward the press.
    fn press_scrollbar(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let area = self.settings_scroll.bounds();
        if !on_lane(event.position, area) {
            return;
        }
        // On the lane, whether or not the pointer ever moved onto it.
        self.scrollbar_hovered = true;
        let offset = -f32::from(self.settings_scroll.offset().y);
        match press_on_lane(event.position, area, offset, self.settings_scroll_max()) {
            LanePress::None => {}
            LanePress::Thumb { grab } => {
                self.scrollbar_drag.start(grab);
                self.keep_scrollbar_visible(cx);
                cx.notify();
            }
            LanePress::Track { delta } => self.scroll_settings(delta, true, cx),
        }
    }

    /// Pointer move, anywhere in the window: the lane is hovered exactly while
    /// the pointer is on it, and a thumb drag follows the pointer until the
    /// button is released.
    fn move_scrollbar_pointer(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let area = self.settings_scroll.bounds();
        let hovered = on_lane(event.position, area);
        let moved = self.scrollbar_drag.pointer_moved(
            event.dragging(),
            event.position,
            area,
            self.settings_scroll_max(),
        );
        if let DragMove::At(offset) = moved {
            self.settings_smooth_scroll.jump_to(offset);
            self.show_settings_scroll_offset(offset);
            self.keep_scrollbar_visible(cx);
        }
        // A drag that just ended redraws too: it was what kept the scrollbar
        // up and the cards covered.
        let redraw = hovered != self.scrollbar_hovered || !matches!(moved, DragMove::Idle);
        self.scrollbar_hovered = hovered;
        if redraw {
            cx.notify();
        }
    }

    /// Left release, anywhere: it ends a thumb drag.
    fn release_scrollbar(&mut self, cx: &mut Context<Self>) {
        if self.scrollbar_drag.end() {
            cx.notify();
        }
    }

    /// Advances the Settings scroll glide and the scrollbar's expand and fade.
    /// Returns whether anything is still moving.
    pub(super) fn step_settings_scroll(
        &mut self,
        dt: f32,
        window_hovered: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.page == Page::Settings {
            // A page that scrolls shows its scrollbar once on the way in, so
            // it does not look fixed until the first wheel notch.
            if !self.scrollbar_page_open {
                self.scrollbar_page_open = true;
                // The scroll range is only known once the page has been laid out.
                self.settings_scroll_range = -1.0;
                self.keep_scrollbar_visible(cx);
            }
            // The pointer leaving the window reaches no mouse listener on
            // Windows (gpui only lowers this flag and redraws), so the lane
            // stops being hovered here rather than when the pointer returns.
            if !window_hovered {
                self.scrollbar_hovered = false;
            }
        } else {
            self.scrollbar_page_open = false;
            self.scrollbar_hovered = false;
        }
        self.scrollbar_drag.retain(self.page, self.is_window_active);

        let max = self.settings_scroll_max();
        let mut moving = self.settings_smooth_scroll.step(dt, max);
        let offset = self.settings_smooth_scroll.offset();
        if offset != -f32::from(self.settings_scroll.offset().y) {
            self.show_settings_scroll_offset(offset);
        }
        // `max` describes the previous frame's layout. When that layout
        // changed the scroll range, the scrollbar just drawn is one frame
        // behind it.
        if self.settings_scroll_range != max {
            self.settings_scroll_range = max;
            moving |= self.page == Page::Settings;
        }

        let overflowing = max > 0.0;
        let active = self.scrollbar_hovered || self.scrollbar_drag.is_active();
        let visible = self.page == Page::Settings
            && overflowing
            && (active
                || self
                    .scrollbar_active_until
                    .is_some_and(|until| Instant::now() < until));
        let step = if dt > 0.0 {
            dt / SCROLLBAR_ANIM_SECS
        } else {
            0.0
        };
        let (opacity, fading) = step_toward(
            self.scrollbar_opacity,
            if visible { 1.0 } else { 0.0 },
            step,
        );
        let (expand, resizing) = step_toward(
            self.scrollbar_expand,
            if visible && active { 1.0 } else { 0.0 },
            step,
        );
        self.scrollbar_opacity = opacity;
        self.scrollbar_expand = expand;
        moving | fading | resizing
    }

    /// Overlay for the Settings scroll area. It takes the wheel so the page
    /// glides, and draws the scrollbar in the right edge of the area.
    pub(super) fn render_settings_scrollbar(
        &self,
        t: FluentTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let thumb = self.settings_scroll_thumb();
        let expand = smoothstep(self.scrollbar_expand);
        let thumb_width =
            THUMB_COLLAPSED_WIDTH + (SCROLLBAR_WIDTH - THUMB_COLLAPSED_WIDTH) * expand;
        let entity = cx.entity().downgrade();

        div()
            .id("settings-scroll-overlay")
            .absolute()
            .inset_0()
            // Painted after the scroll container, this runs before GPUI's own
            // wheel handler, which jumps by whole notches; stopping the event
            // keeps that handler from seeing it.
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                cx.stop_propagation();
                let delta = event.delta.pixel_delta(window.line_height());
                // Shift+wheel and a tilted wheel scroll a vertical page too,
                // as they do through GPUI's own handler.
                let steps = if delta.y == Pixels::ZERO {
                    delta.x
                } else {
                    delta.y
                };
                this.scroll_settings(-f32::from(steps), !event.delta.precise(), cx);
            }))
            // The window-wide pointer listeners live here (see
            // [`Self::listen_for_scrollbar_input`]); the lane below only
            // draws.
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| Self::listen_for_scrollbar_input(&entity, window),
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(SCROLLBAR_WIDTH))
                    .opacity(self.scrollbar_opacity)
                    .when(thumb.is_some(), |el| {
                        el.child(
                            // Track: only lit while the scrollbar is expanded.
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(px(SCROLLBAR_WIDTH * 0.5))
                                .bg(lerp_rgba(gpui::rgba(0x00000000), t.scrollbar_track, expand)),
                        )
                    })
                    .when_some(thumb, |el, thumb| {
                        el.child(
                            div()
                                .absolute()
                                .top(px(thumb.top))
                                .right_0()
                                .w(px(thumb_width))
                                .h(px(thumb.height))
                                .rounded(px(THUMB_RADIUS))
                                .bg(t.scrollbar_thumb),
                        )
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui::size;

    use super::*;

    /// Steps `scroll` at `fps` until it comes to rest, returning the offsets
    /// it showed along the way, the resting one included.
    fn glide(scroll: &mut SmoothScroll, max: f32, fps: f32) -> Vec<f32> {
        let mut shown = Vec::new();
        while scroll.step(1.0 / fps, max) {
            shown.push(scroll.offset());
        }
        shown.push(scroll.offset());
        shown
    }

    #[test]
    fn smooth_scroll_glides_to_its_target_and_stops() {
        let mut scroll = SmoothScroll::default();
        assert!(
            !scroll.step(1.0 / 60.0, 1000.0),
            "nothing to animate at rest"
        );

        // One wheel notch.
        scroll.scroll_by(72.0);
        let shown = glide(&mut scroll, 1000.0, 60.0);
        assert!(
            shown.len() < 30,
            "one notch should settle within half a second, took {} frames",
            shown.len()
        );
        assert!((shown[shown.len() - 1] - 72.0).abs() < 1e-3);
        // It glides up to the target: forward all the way, never past it.
        assert!(shown
            .windows(2)
            .all(|pair| pair[0] < pair[1] && pair[1] <= 72.0));
        assert!(
            (shown[0] - 72.0).abs() > 40.0,
            "the first frame should cover only part of the notch"
        );

        // At rest nothing moves, so no further frame is asked for.
        let resting = scroll.offset();
        assert!(!scroll.step(1.0 / 60.0, 1000.0));
        assert_eq!(scroll.offset(), resting);
    }

    #[test]
    fn smooth_scroll_stays_inside_the_content() {
        let mut scroll = SmoothScroll::default();
        scroll.scroll_by(-50.0);
        glide(&mut scroll, 500.0, 60.0);
        assert_eq!(scroll.offset(), 0.0, "cannot scroll above the top");

        scroll.scroll_by(10_000.0);
        glide(&mut scroll, 500.0, 60.0);
        assert!(
            (scroll.offset() - 500.0).abs() < 1e-3,
            "stops at the end of the content"
        );

        // A glide under way when the content shrinks (a section collapses)
        // ends where the content now does.
        scroll.jump_to(100.0);
        scroll.scroll_by(400.0);
        glide(&mut scroll, 250.0, 60.0);
        assert!((scroll.offset() - 250.0).abs() < 1e-3);
    }

    #[test]
    fn smooth_scroll_adds_up_notches_and_snaps_jumps() {
        let mut scroll = SmoothScroll::default();
        scroll.scroll_by(72.0);
        scroll.scroll_by(72.0);
        glide(&mut scroll, 1000.0, 60.0);
        assert!((scroll.offset() - 144.0).abs() < 1e-3);

        // A thumb drag shows where the pointer is at once, with nothing left
        // to glide to afterwards.
        scroll.jump_to(300.0);
        assert_eq!(scroll.offset(), 300.0);
        assert!(!scroll.step(1.0 / 60.0, 1000.0));
    }

    #[test]
    fn smooth_scroll_glides_the_same_at_any_frame_rate() {
        let mut at_60 = SmoothScroll::default();
        let mut at_120 = SmoothScroll::default();
        at_60.scroll_by(72.0);
        at_120.scroll_by(72.0);
        for _ in 0..12 {
            at_60.step(1.0 / 60.0, 1000.0);
        }
        for _ in 0..24 {
            at_120.step(1.0 / 120.0, 1000.0);
        }
        assert!((at_60.offset() - at_120.offset()).abs() < 0.01);
        // A fifth of a second in, a single notch is mostly behind it.
        assert!(at_60.offset() > 60.0 && at_60.offset() < 72.0);
    }

    #[test]
    fn thumb_takes_of_the_track_what_the_viewport_takes_of_the_content() {
        // A 500px viewport on 1500px of content: the thumb is a third of the track.
        let start = scroll_thumb(500.0, 0.0, 1000.0).expect("overflowing");
        assert!((start.height - 500.0 / 3.0).abs() < 1e-3);
        assert_eq!(start.top, 0.0);

        let end = scroll_thumb(500.0, 1000.0, 1000.0).expect("overflowing");
        assert!(
            (end.top + end.height - 500.0).abs() < 1e-3,
            "the thumb ends flush with the track"
        );

        let mid = scroll_thumb(500.0, 500.0, 1000.0).expect("overflowing");
        assert!((mid.top - end.top / 2.0).abs() < 1e-3);

        // An offset past either end, as a drag can ask for, stays on the track.
        let past = scroll_thumb(500.0, 5000.0, 1000.0).expect("overflowing");
        assert!((past.top - end.top).abs() < 1e-3);

        // Content that fits has no thumb.
        assert!(scroll_thumb(500.0, 0.0, 0.0).is_none());
    }

    #[test]
    fn thumb_keeps_a_minimum_length_and_drags_back_to_its_offset() {
        // WinUI never shows a thumb shorter than 30px.
        let thumb = scroll_thumb(100.0, 0.0, 9900.0).expect("overflowing");
        assert!((thumb.height - THUMB_MIN_HEIGHT).abs() < 1e-3);

        // Dragging the thumb somewhere and asking which offset that is must
        // agree with where the offset put the thumb.
        let (viewport, max) = (520.0, 980.0);
        for offset in [0.0, 123.4, 500.0, max] {
            let thumb = scroll_thumb(viewport, offset, max).expect("overflowing");
            assert!((scroll_offset_for_thumb(thumb.top, viewport, max) - offset).abs() < 1e-2);
        }
        assert_eq!(scroll_offset_for_thumb(-40.0, viewport, max), 0.0);
        assert_eq!(scroll_offset_for_thumb(4000.0, viewport, max), max);
        assert_eq!(scroll_offset_for_thumb(40.0, viewport, 0.0), 0.0);
    }

    /// A 372px-wide scroll area 500px tall, set 36px below the top of the
    /// window like the Settings one, under the titlebar.
    fn scroll_area() -> Bounds<Pixels> {
        Bounds::new(point(px(0.0), px(36.0)), size(px(372.0), px(500.0)))
    }

    #[test]
    fn lane_is_the_right_edge_of_the_scroll_area() {
        let area = scroll_area();
        let on_lane_at = |x: f32, y: f32| on_lane(point(px(x), px(y)), area);
        assert!(on_lane_at(372.0 - 1.0, 100.0));
        assert!(on_lane_at(372.0 - SCROLLBAR_WIDTH, 100.0));
        // The px before the lane is a card's.
        assert!(!on_lane_at(372.0 - SCROLLBAR_WIDTH - 1.0, 100.0));
        // Above the area is the titlebar, below it the footer.
        assert!(!on_lane_at(372.0 - 1.0, 35.0));
        assert!(!on_lane_at(372.0 - 1.0, 536.0));
    }

    #[test]
    fn lane_press_grabs_the_thumb_or_pages_the_track() {
        // A 500px viewport on 1500px of content: a third of the track is thumb.
        let area = scroll_area();
        let (max, end) = (1000.0, area.right() - px(5.0));
        let press_at = |y: f32, offset: f32| {
            press_on_lane(point(end, area.origin.y + px(y)), area, offset, max)
        };

        assert_eq!(press_at(40.0, 0.0), LanePress::Thumb { grab: 40.0 });
        // Below the thumb, which spans 0..=167px: page down one viewport.
        assert_eq!(press_at(400.0, 0.0), LanePress::Track { delta: 500.0 });
        // Above it, at the end of the content: page up.
        assert_eq!(press_at(10.0, max), LanePress::Track { delta: -500.0 });

        // Over a card, on the titlebar or below the area is another element's.
        assert_eq!(
            press_on_lane(point(px(200.0), px(100.0)), area, 0.0, max),
            LanePress::None
        );
        assert_eq!(
            press_on_lane(point(end, px(10.0)), area, 0.0, max),
            LanePress::None
        );
        // Content that fits has nothing to grab.
        assert_eq!(
            press_on_lane(point(end, area.origin.y + px(40.0)), area, 0.0, 0.0),
            LanePress::None
        );
    }

    #[test]
    fn thumb_drag_follows_the_pointer_wherever_it_goes() {
        let area = scroll_area();
        let max = 1000.0;
        let mut drag = ThumbDrag::default();
        let start = point(area.right() - px(5.0), area.origin.y + px(40.0));
        let LanePress::Thumb { grab } = press_on_lane(start, area, 0.0, max) else {
            panic!("the thumb starts at the top of the track");
        };
        drag.start(grab);
        assert!(drag.is_active());

        // Pulled 200px down the lane: the point it was grabbed at stays under
        // the pointer.
        let pulled = point(area.right() - px(5.0), area.origin.y + px(240.0));
        let DragMove::At(offset) = drag.pointer_moved(true, pulled, area, max) else {
            panic!("a drag is under way");
        };
        let thumb = scroll_thumb(500.0, offset, max).expect("overflowing");
        assert!((thumb.top - 200.0).abs() < 1e-3, "thumb top {}", thumb.top);

        // Drifting sideways neither stalls nor ends it. Over a card, off the
        // left of the window, far to the right of it: only the height counts.
        for x in [200.0, -60.0, 900.0] {
            assert_eq!(
                drag.pointer_moved(true, point(px(x), pulled.y), area, max),
                DragMove::At(offset)
            );
        }
        assert!(drag.is_active());

        // Carried past either end of the track, the thumb waits at that end.
        assert_eq!(
            drag.pointer_moved(true, point(px(-60.0), px(-400.0)), area, max),
            DragMove::At(0.0)
        );
        assert_eq!(
            drag.pointer_moved(true, point(px(900.0), px(9000.0)), area, max),
            DragMove::At(max)
        );
    }

    #[test]
    fn thumb_drag_ends_on_release_and_stays_ended() {
        let area = scroll_area();
        let over_a_card = point(px(200.0), area.origin.y + px(240.0));
        let mut drag = ThumbDrag::default();
        drag.start(40.0);
        assert!(matches!(
            drag.pointer_moved(true, over_a_card, area, 1000.0),
            DragMove::At(_)
        ));

        // Released over the card, far from the lane.
        assert!(drag.end());
        assert!(!drag.is_active());
        // The pointer moving on, the button down again or not, drags
        // nothing...
        assert_eq!(
            drag.pointer_moved(true, over_a_card, area, 1000.0),
            DragMove::Idle
        );
        // ...and no drag is left to end.
        assert!(!drag.end());
    }

    #[test]
    fn thumb_drag_recovers_when_the_release_goes_unseen() {
        // Released over another window, which took the pointer with it: no
        // mouse-up reaches the scrollbar, and the pointer comes back with the
        // button up.
        let area = scroll_area();
        let back_on_the_lane = point(area.right() - px(5.0), area.origin.y + px(120.0));
        let mut drag = ThumbDrag::default();
        drag.start(40.0);
        assert!(matches!(
            drag.pointer_moved(true, back_on_the_lane, area, 1000.0),
            DragMove::At(_)
        ));
        assert_eq!(
            drag.pointer_moved(false, back_on_the_lane, area, 1000.0),
            DragMove::Released
        );
        assert!(!drag.is_active(), "the scrollbar can hide again");
        // The thumb is not picked up again without a press on the lane.
        assert_eq!(
            drag.pointer_moved(true, back_on_the_lane, area, 1000.0),
            DragMove::Idle
        );

        // A drag whose content comes to fit under it (the window grew) has no
        // thumb left to carry, and ends as well.
        drag.start(40.0);
        assert_eq!(
            drag.pointer_moved(true, back_on_the_lane, area, 0.0),
            DragMove::Released
        );
        assert!(!drag.is_active());
    }

    #[test]
    fn thumb_drag_ends_on_leaving_settings_or_losing_the_window() {
        let mut drag = ThumbDrag::default();
        drag.start(40.0);
        assert!(!drag.retain(Page::Settings, true));
        assert!(
            drag.is_active(),
            "nothing changes while Settings shows in the active window"
        );

        // Escape leaves Settings: the scrollbar is gone, and so is its drag.
        assert!(drag.retain(Page::Main, true));
        assert!(!drag.is_active());

        // Switched away mid-drag: the release lands in another window, so the
        // drag ends at once.
        drag.start(40.0);
        assert!(drag.retain(Page::Settings, false));
        assert!(!drag.is_active());
        assert!(!drag.retain(Page::Settings, false), "nothing left to end");
    }
}
