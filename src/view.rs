// SPDX-License-Identifier: GPL-3.0-only

//! The text area: it sizes the document to the space it gets, shows the image of
//! it, and turns the mouse and the input method into edits.

use std::ops::Range;

use std::time::Duration;

use cosmic_gpui::{CosmicTheme, rgba};
use cosmic_text::{Action, Edit};
use gpui::{
    App, Bounds, ContentMask, Context, Corners, DispatchPhase, ElementInputHandler, Entity,
    EntityInputHandler, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollEvent, TextAlign, TextRun, UTF16Selection, Window, canvas, div, fill, font, point,
    prelude::*, px, size,
};

use crate::{raster, window::Editor};

/// How often a selection held past an edge scrolls.
const SCROLL_EVERY: Duration = Duration::from_millis(30);

/// Where the text area was last drawn, to make sense of the mouse.
#[derive(Clone, Copy, Default)]
pub struct Layout {
    /// The part to the right of the line numbers.
    pub text: Bounds<Pixels>,
    pub scale: f32,
}

/// What [`Editor::lay_out`] found for one frame.
pub struct Frame {
    /// Line numbers and how far down each starts.
    numbers: Vec<(usize, f32)>,
    gutter: f32,
    line_height: f32,
    font_size: f32,
}

impl Editor {
    /// Fits the active document into `bounds` and redraws it if it changed.
    fn lay_out(&mut self, bounds: Bounds<Pixels>, scale: f32) -> Frame {
        let metrics = self.config.metrics(self.zoom);
        let device =
            cosmic_text::Metrics::new(metrics.font_size * scale, metrics.line_height * scale);
        let tab = &mut self.tabs[self.active];
        let lines = tab.document.editor.with_buffer(|buffer| buffer.lines.len());
        // Monospace digits are about six tenths as wide as they are tall.
        let gutter = if self.config.line_numbers {
            (lines.to_string().len() as f32 + 2.0) * metrics.font_size * 0.6
        } else {
            0.0
        };
        let text = Bounds {
            origin: bounds.origin + point(px(gutter), px(0.0)),
            size: size(
                (bounds.size.width - px(gutter)).max(px(1.0)),
                bounds.size.height,
            ),
        };
        let (width, height) = (
            (f32::from(text.size.width) * scale).round() as u32,
            (f32::from(text.size.height) * scale).round() as u32,
        );
        self.layout = Layout { text, scale };

        let editor = &mut tab.document.editor;
        editor.with_buffer_mut(|buffer| {
            buffer.set_metrics_and_size(device, Some(width as f32), Some(height as f32));
        });
        editor.shape_as_needed(&mut self.fonts, true);
        let stale = editor.redraw() || tab.drawn != Some((width, height));
        if stale {
            let image = raster::draw(
                &mut tab.document,
                &mut self.fonts,
                &mut self.swash,
                width,
                height,
                self.config.highlight_current_line,
            );
            tab.drawn = Some((width, height));
            if let Some(old) = std::mem::replace(&mut tab.image, image) {
                self.discarded.push(old);
            }
        }

        let mut numbers: Vec<(usize, f32)> = Vec::new();
        if self.config.line_numbers {
            tab.document.editor.with_buffer(|buffer| {
                for run in buffer.layout_runs() {
                    // A wrapped line is numbered once.
                    if numbers
                        .last()
                        .is_none_or(|(line, _)| *line != run.line_i + 1)
                    {
                        numbers.push((run.line_i + 1, run.line_top / scale));
                    }
                }
            });
        }
        Frame {
            numbers,
            gutter,
            line_height: metrics.line_height,
            font_size: metrics.font_size,
        }
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, frame: Frame, window: &mut Window, cx: &mut App) {
        for old in self.discarded.drain(..) {
            if let Err(error) = window.drop_image(old) {
                log::warn!("cannot release an image: {error}");
            }
        }
        let text = self.layout.text;
        if let Some(image) = self.tabs[self.active].image.clone() {
            window.with_content_mask(Some(ContentMask { bounds: text }), |window| {
                if let Err(error) =
                    window.paint_image(text, text, Corners::default(), image, 0, false)
                {
                    log::error!("cannot show the text: {error}");
                }
            });
        }

        let theme = CosmicTheme::get(cx);
        let ink = rgba(theme.background(false).on);
        let ground = rgba(theme.background(false).base);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for (number, top) in frame.numbers {
                let label = number.to_string();
                let run = TextRun {
                    len: label.len(),
                    font: font("monospace"),
                    color: ink.opacity(0.5).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window.text_system().shape_line(
                    label.into(),
                    px(frame.font_size),
                    &[run],
                    None,
                );
                // Right aligned, one digit's width clear of the text.
                let x = bounds.origin.x + px(frame.gutter - frame.font_size * 0.6) - line.width;
                let origin = point(x, bounds.origin.y + px(top));
                if let Err(error) = line.paint(
                    origin,
                    px(frame.line_height),
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                ) {
                    log::error!("cannot draw a line number: {error}");
                }
            }
            // What the input method is composing, which is not in the text yet.
            if !self.preedit.is_empty() {
                let run = TextRun {
                    len: self.preedit.len(),
                    font: font("monospace"),
                    color: ink.into(),
                    background_color: None,
                    underline: Some(Default::default()),
                    strikethrough: None,
                };
                let line = window.text_system().shape_line(
                    self.preedit.clone().into(),
                    px(frame.font_size),
                    &[run],
                    None,
                );
                let origin = self.cursor_origin().unwrap_or(text.origin);
                let plate = Bounds::new(origin, size(line.width, px(frame.line_height)));
                window.paint_quad(fill(plate, ground));
                if let Err(error) = line.paint(
                    origin,
                    px(frame.line_height),
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                ) {
                    log::error!("cannot draw the composed text: {error}");
                }
            }
        });
    }

    /// The top left of the cursor, in window coordinates.
    fn cursor_origin(&self) -> Option<Point<Pixels>> {
        let editor = &self.tabs[self.active].document.editor;
        let (x, y) = editor.cursor_position()?;
        let scroll = editor.with_buffer(|buffer| buffer.scroll().horizontal);
        let Layout { text, scale } = self.layout;
        Some(text.origin + point(px((x as f32 - scroll) / scale), px(y as f32 / scale)))
    }

    /// A window position in the buffer's own device pixels.
    fn buffer_point(&self, position: Point<Pixels>) -> (i32, i32) {
        let Layout { text, scale } = self.layout;
        let scroll = self.tabs[self.active]
            .document
            .editor
            .with_buffer(|buffer| buffer.scroll().horizontal);
        let at = position - text.origin;
        (
            (f32::from(at.x) * scale + scroll) as i32,
            (f32::from(at.y) * scale) as i32,
        )
    }

    fn pointer_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        let (x, y) = self.buffer_point(event.position);
        // Shift and a click stretch the selection from where the cursor was.
        let action = match event.click_count {
            _ if event.modifiers.shift => Action::Drag { x, y },
            1 => Action::Click { x, y },
            2 => Action::DoubleClick { x, y },
            _ => Action::TripleClick { x, y },
        };
        if event.modifiers.shift {
            self.begin_selection();
        }
        self.dragging = true;
        self.act(action, cx);
    }

    fn pointer_moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.stop_dragging();
            return;
        }
        let (x, y) = self.buffer_point(event.position);
        self.act(Action::Drag { x, y }, cx);
        self.drag_position = event.position;
        if self.overshoot() == px(0.0) {
            self.auto_scroll = None;
        } else if self.auto_scroll.is_none() {
            self.auto_scroll = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(SCROLL_EVERY).await;
                    if this
                        .update(cx, |this, cx| this.scroll_the_drag(cx))
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
    }

    fn stop_dragging(&mut self) {
        self.dragging = false;
        self.auto_scroll = None;
    }

    /// How far the pointer is above (negative) or below the text.
    fn overshoot(&self) -> Pixels {
        let text = self.layout.text;
        let y = self.drag_position.y;
        (y - text.bottom()).max(px(0.0)) + (y - text.top()).min(px(0.0))
    }

    /// One step of scrolling while a selection is held past an edge. The
    /// further past, the faster.
    fn scroll_the_drag(&mut self, cx: &mut Context<Self>) {
        let pixels = f32::from(self.overshoot()) * self.layout.scale / 2.0;
        self.act(Action::Scroll { pixels }, cx);
        let (x, y) = self.buffer_point(self.drag_position);
        self.act(Action::Drag { x, y }, cx);
    }

    fn scrolled(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let line = px(self.config.metrics(self.zoom).line_height);
        let delta = event.delta.pixel_delta(line, self.layout.text.size);
        let scale = self.layout.scale;
        let editor = &mut self.tabs[self.active].document.editor;
        if delta.x != px(0.0) && !self.config.word_wrap {
            editor.with_buffer_mut(|buffer| {
                let mut scroll = buffer.scroll();
                scroll.horizontal = (scroll.horizontal - f32::from(delta.x) * scale).max(0.0);
                buffer.set_scroll(scroll);
            });
        }
        let mut editor = editor.borrow_with(&mut self.fonts);
        editor.action(Action::Scroll {
            pixels: -f32::from(delta.y) * scale,
        });
        editor.set_redraw(true);
        cx.notify();
    }

    pub(crate) fn text_area(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view: Entity<Self> = cx.entity();
        let prepare = view.clone();
        let focus = self.focus.clone();
        div()
            .id("text")
            .flex_1()
            .min_h_0()
            .cursor_text()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::pointer_down))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(event.position, window, cx);
                }),
            )
            .on_scroll(cx.listener(|this, event, _, cx| this.scrolled(event, cx)))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let scale = window.scale_factor();
                        prepare.update(cx, |this, _| this.lay_out(bounds, scale))
                    },
                    move |bounds, frame, window, cx| {
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, view.clone()),
                            cx,
                        );
                        // Heard from the whole window, so that a selection can be
                        // dragged past the edges of the text.
                        let moved = view.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble {
                                moved.update(cx, |this, cx| this.pointer_moved(event, cx));
                            }
                        });
                        let released = view.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                                released.update(cx, |this, _| this.stop_dragging());
                            }
                        });
                        view.update(cx, |this, cx| this.paint(bounds, frame, window, cx));
                    },
                )
                .size_full(),
            )
    }
}

/// Typing. The document is not offered to the input method, only the place to
/// put what it composes.
impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.preedit.is_empty()).then(|| 0..self.preedit.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let composed = std::mem::take(&mut self.preedit);
        self.type_text(&composed, cx);
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preedit.clear();
        self.type_text(text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preedit = text.to_owned();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = px(self.config.metrics(self.zoom).line_height);
        self.cursor_origin()
            .map(|origin| Bounds::new(origin, size(px(1.0), line)))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}
