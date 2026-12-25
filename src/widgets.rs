use crate::skin::{Feel, Ink, KNOB, LINE, Part, Skin, Strip, Tag, Tagged, Way};
use eframe::egui::{self, Event, EventFilter, Id, Key, Order, Pos2, Rect, Response, Role, Sense, Ui, WidgetInfo, pos2, vec2};
use std::time::{Duration, Instant};

const DROP_ROWS: i32 = 12;
const FREE: f32 = f32::INFINITY;

fn repeats(context: &egui::Context, response: &Response) -> bool {
    let key = response.id.with("next");
    if !response.is_pointer_button_down_on() {
        context.data_mut(|d| d.remove::<Instant>(key));
        return false;
    }
    let now = Instant::now();
    let next: Option<Instant> = context.data(|d| d.get_temp(key));
    context.request_repaint_after(Duration::from_millis(40));
    if next.is_some_and(|at| now < at) {
        return false;
    }
    let pause = Duration::from_millis(if next.is_none() { 400 } else { 40 });
    context.data_mut(|d| d.insert_temp(key, now + pause));
    true
}

#[derive(Clone, Default)]
struct Typing {
    words: String,
    fresh: bool,
}

pub struct Board<'a> {
    pub ui: &'a mut Ui,
    pub skin: &'a dyn Skin,
    pub origin: Pos2,
    pub enabled: bool,
}

impl Board<'_> {
    pub fn area(&self, x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect::from_min_size(self.origin + vec2(x, y), vec2(width, height))
    }

    pub fn touch(&self, name: &str, area: Rect, sense: Sense) -> Response {
        self.ui.interact(area, Id::unique(("sift", name)), if self.enabled { sense } else { Sense::hover() })
    }

    pub fn feel(&self, response: &Response) -> Feel {
        let over = response.hovered();
        Feel { on: self.enabled, down: response.is_pointer_button_down_on() && over, over: over && self.enabled, focus: response.has_focus() }
    }

    fn write(&self, at: Pos2, words: &str, room: f32, ink: Ink) {
        self.skin.write(self.ui.painter(), at, words, room, if self.enabled { ink } else { Ink::Off });
    }

    pub fn label(&self, x: f32, y: f32, words: &str) {
        self.write(self.origin + vec2(x, y), words, FREE, Ink::Plain);
    }

    pub fn hint(&self, x: f32, y: f32, words: &str) {
        self.write(self.origin + vec2(x, y), words, FREE, Ink::Hint);
    }

    pub fn group(&self, area: Rect, title: &str) {
        self.skin.group(self.ui.painter(), area, title, self.enabled);
    }

    pub fn button(&self, area: Rect, words: &str, part: Part) -> bool {
        let response = self.touch(words, area, Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, self.enabled, words));
        self.skin.button(self.ui.painter(), area, words, part, self.feel(&response));
        response.clicked()
    }

    pub fn check(&self, x: f32, y: f32, words: &str, tag: Option<Tag>, on: &mut bool) {
        let area = Rect::from_min_size(self.origin + vec2(x, y), self.skin.mark_size(words, tag));
        let response = self.touch(words, area, Sense::click());
        response.widget_info(|| WidgetInfo::selected(Role::CheckBox, self.enabled, *on, words));
        if response.clicked() {
            *on = !*on;
        }
        self.skin.check(self.ui.painter(), area, words, tag, *on, self.feel(&response));
    }

    pub fn radio(&self, x: f32, y: f32, words: &str, on: bool) -> bool {
        let area = Rect::from_min_size(self.origin + vec2(x, y), self.skin.mark_size(words, None));
        let response = self.touch(words, area, Sense::click());
        response.widget_info(|| WidgetInfo::selected(Role::RadioButton, self.enabled, on, words));
        self.skin.radio(self.ui.painter(), area, words, on, self.feel(&response));
        response.clicked()
    }

    fn arrow(&self, name: &str, area: Rect, way: Way, small: bool) -> Response {
        let response = self.touch(name, area, Sense::drag());
        self.skin.arrow(self.ui.painter(), area, way, small, self.feel(&response));
        response
    }

    pub fn spin(&mut self, name: &str, area: Rect, value: &mut i32, low: i32, high: i32, step: i32) {
        let field = self.touch(name, area.with_max_x(area.right() - KNOB), Sense::click());
        field.widget_info(|| WidgetInfo::slider(self.enabled, *value as f64, name));
        let context = self.ui.ctx().clone();
        let id = field.id;
        if field.clicked() || field.is_pointer_button_down_on() && !field.has_focus() {
            field.request_focus();
        }
        if field.gained_focus() {
            context.data_mut(|d| d.insert_temp(id, Typing { words: value.to_string(), fresh: true }));
        }
        let mut move_by = 0;
        if field.has_focus() {
            context.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { vertical_arrows: true, horizontal_arrows: true, ..Default::default() }));
            let mut typing: Typing = context.data(|d| d.get_temp(id)).unwrap_or(Typing { words: value.to_string(), fresh: true });
            let events = context.input(|i| i.events.clone());
            for event in events {
                match event {
                    Event::Text(words) => {
                        if low < 0 && words.starts_with('-') {
                            typing.words="-".into();
                            typing.fresh=false;
                        }
                        for digit in words.chars().filter(char::is_ascii_digit) {
                            if std::mem::take(&mut typing.fresh) {
                                typing.words.clear();
                            }
                            if typing.words.len() < 3 {
                                typing.words.push(digit);
                            }
                        }
                    }
                    Event::Key { key: Key::Backspace, pressed: true, .. } => {
                        if std::mem::take(&mut typing.fresh) {
                            typing.words.clear();
                        }
                        typing.words.pop();
                    }
                    Event::Key { key: Key::ArrowUp, pressed: true, .. } => move_by += step,
                    Event::Key { key: Key::ArrowDown, pressed: true, .. } => move_by -= step,
                    _ => {}
                }
            }
            *value = typing.words.parse().unwrap_or(low.max(0)).clamp(low, high);
            context.data_mut(|d| d.insert_temp(id, typing));
        }
        let buttons = Rect::from_min_max(pos2(area.right() - KNOB - 2.0, area.top() + 2.0), area.max - vec2(2.0, 2.0));
        self.skin.well(self.ui.painter(), area, self.feel(&field));
        let half = (buttons.height() / 2.0).floor();
        let up = self.arrow(&format!("{name} up"), buttons.with_max_y(buttons.top() + half), Way::Up, true);
        let down = self.arrow(&format!("{name} down"), buttons.with_min_y(buttons.top() + half), Way::Down, true);
        move_by += step * (repeats(&context, &up) as i32 - repeats(&context, &down) as i32);
        if move_by != 0 {
            *value = ((*value + move_by).div_euclid(step) * step).clamp(low, high);
            context.data_mut(|d| d.insert_temp(id, Typing { words: value.to_string(), fresh: true }));
        }
        let typing: Option<Typing> = field.has_focus().then(|| context.data(|d| d.get_temp(id))).flatten();
        let words = typing.as_ref().map_or(value.to_string(), |t| t.words.clone());
        let at = area.min + self.skin.metrics().digits;
        let width = self.skin.width(&words);
        match typing {
            Some(Typing { fresh: true, .. }) => {
                self.skin.picked(self.ui.painter(), Rect::from_min_size(at, vec2(width, LINE)));
                self.write(at, &words, FREE, Ink::Picked);
            }
            other => {
                self.write(at, &words, FREE, Ink::Plain);
                if other.is_some() && context.input(|i| i.time).fract() < 0.5 {
                    self.skin.caret(self.ui.painter(), at + vec2(width, 0.0));
                }
            }
        }
        if field.has_focus() {
            context.request_repaint_after(Duration::from_millis(250));
        }
    }

    pub fn scrollbar(&mut self, name: &str, area: Rect, top: &mut i32, total: i32, shown: i32) {
        let most = (total - shown).max(0);
        let enabled = std::mem::replace(&mut self.enabled, most > 0);
        let context = &self.ui.ctx().clone();
        let nub = self.skin.metrics().nub;
        if nub > 0.0 {
            let up = self.arrow(&format!("{name} up"), area.with_max_y(area.top() + nub), Way::Up, false);
            let down = self.arrow(&format!("{name} down"), area.with_min_y(area.bottom() - nub), Way::Down, false);
            *top += repeats(context, &down) as i32 - repeats(context, &up) as i32;
        }
        let track = Rect::from_min_max(area.min + vec2(0.0, nub), area.max - vec2(0.0, nub));
        let gutter = self.touch(&format!("{name} track"), track, Sense::click_and_drag());
        self.skin.track(self.ui.painter(), track);
        if most > 0 {
            let height = (track.height() * shown as f32 / total as f32).max(8.0).round();
            let room = track.height() - height;
            let place = |top: i32| Rect::from_min_size(pos2(track.left(), (track.top() + room * top as f32 / most as f32).round()), vec2(track.width(), height));
            let key = gutter.id.with("grip");
            if let Some(at) = gutter.interact_pointer_pos() {
                if gutter.drag_started() || gutter.clicked() {
                    let thumb = place((*top).clamp(0, most));
                    let from = context.input(|i| i.pointer.press_origin()).unwrap_or(at);
                    if thumb.contains(from) {
                        context.data_mut(|d| d.insert_temp(key, from.y - thumb.top()));
                    } else {
                        context.data_mut(|d| d.remove::<f32>(key));
                        *top += if from.y < thumb.top() { -shown } else { shown };
                    }
                }
                if let Some(grip) = context.data(|d| d.get_temp::<f32>(key)).filter(|_| gutter.dragged() && room > 0.0) {
                    *top = ((at.y - grip - track.top()) / room * most as f32).round() as i32;
                }
            }
            *top = (*top).clamp(0, most);
            self.skin.thumb(self.ui.painter(), place(*top), self.feel(&gutter));
        }
        *top = (*top).clamp(0, most);
        self.enabled = enabled;
    }

    pub fn wheel(&self, name: &str, area: Rect, row: f32, top: &mut i32) {
        if !self.ui.rect_contains_pointer(area) {
            return;
        }
        let key = Id::unique(("wheel", name));
        let context = self.ui.ctx();
        let turned = context.input(|i| i.smooth_scroll_delta().y) + context.data(|d| d.get_temp::<f32>(key)).unwrap_or(0.0);
        let rows = (turned / row).trunc();
        *top -= rows as i32;
        context.data_mut(|d| d.insert_temp(key, turned - rows * row));
    }

    pub fn combo(&mut self, name: &str, area: Rect, options: &[String], chosen: &mut usize) -> bool {
        let before = *chosen;
        let context = self.ui.ctx().clone();
        let response = self.touch(name, area, Sense::click());
        let current = options.get(*chosen).cloned().unwrap_or_default();
        response.widget_info(|| WidgetInfo::labeled(Role::ComboBox, self.enabled, format!("{name} {current}")));
        let key = Id::unique("open list");
        let mut open = context.data(|d| d.get_temp::<Id>(key)) == Some(response.id);
        let was_open = open;
        if response.clicked() {
            open = !open;
            response.request_focus();
            context.data_mut(|d| d.insert_temp(response.id, *chosen as i32 - DROP_ROWS / 2));
        }
        if response.has_focus() {
            context.memory_mut(|m| m.set_focus_lock_filter(response.id, EventFilter { vertical_arrows: true, ..Default::default() }));
            let (moved, typed) = context.input(|i| {
                let typed = i.events.iter().find_map(|e| if let Event::Text(words) = e { words.trim().to_lowercase().chars().next() } else { None });
                (i.num_presses(Key::ArrowDown) as i32 - i.num_presses(Key::ArrowUp) as i32, typed)
            });
            *chosen = (*chosen as i32 + moved).clamp(0, options.len() as i32 - 1) as usize;
            if let Some(letter) = typed {
                let starts = |i: &usize| options[*i].to_lowercase().starts_with(letter);
                if let Some(next) = (*chosen + 1..options.len()).chain(0..*chosen).find(starts) {
                    *chosen = next;
                }
            }
        }
        let knob = Rect::from_min_max(pos2(area.right() - KNOB - 2.0, area.top() + 2.0), area.max - vec2(2.0, 2.0));
        let shown = options.get(*chosen).map_or("", String::as_str);
        self.skin.chooser(self.ui.painter(), area, knob, shown, open, self.feel(&response));
        if open && self.enabled {
            let item = self.skin.metrics().item;
            let [gap, pad] = self.skin.metrics().drop;
            let rows = (options.len() as i32).min(DROP_ROWS);
            let list = Rect::from_min_size(area.left_bottom() + vec2(0.0, gap), vec2(area.width(), rows as f32 * item + 2.0 * pad));
            let mut top: i32 = context.data(|d| d.get_temp(response.id)).unwrap_or(0);
            let picked = egui::Area::new(response.id.with("list")).order(Order::Foreground).fixed_pos(list.min).constrain(false).show(&context, |ui| {
                let _ = ui.allocate_rect(list, Sense::click_and_drag());
                ui.set_clip_rect(context.content_rect());
                let mut drop = Board { ui, skin: self.skin, origin: list.min, enabled: true };
                drop.skin.drop(drop.ui.painter(), list);
                let mut inside = list.shrink(pad);
                drop.wheel(name, list, item, &mut top);
                if options.len() as i32 > rows {
                    let bar = drop.skin.metrics().bar;
                    drop.scrollbar(&format!("{name} list"), inside.with_min_x(inside.right() - bar), &mut top, options.len() as i32, rows);
                    inside.max.x -= bar;
                }
                top = top.clamp(0, options.len() as i32 - rows);
                let over = context.pointer_latest_pos().filter(|at| inside.contains(*at)).map(|at| top as usize + ((at.y - inside.top()) / item) as usize);
                let hot = over.unwrap_or(*chosen);
                for row in 0..rows as usize {
                    let index = top as usize + row;
                    let Some(words) = options.get(index) else { break };
                    let line = Rect::from_min_size(inside.min + vec2(0.0, row as f32 * item), vec2(inside.width(), item));
                    drop.skin.line(drop.ui.painter(), line, index == hot, false);
                    drop.row(line, 3.0, words, if index == hot { Ink::Picked } else { Ink::Plain });
                }
                over.filter(|i| *i < options.len() && context.input(|i| i.pointer.primary_released()))
            });
            context.data_mut(|d| d.insert_temp(response.id, top));
            let pressed_away = was_open && context.input(|i| i.pointer.any_pressed()) && context.pointer_latest_pos().is_some_and(|at| !list.contains(at) && !area.contains(at));
            if let Some(index) = picked.inner {
                *chosen = index;
                open = false;
            } else if pressed_away || context.input(|i| i.key_pressed(Key::Escape) || i.key_pressed(Key::Enter)) {
                open = false;
            }
        }
        if open {
            context.data_mut(|d| d.insert_temp(key, response.id));
        } else if was_open {
            context.data_mut(|d| d.remove::<Id>(key));
        }
        *chosen != before
    }

    fn row(&self, line: Rect, left: f32, words: &str, ink: Ink) {
        self.write(line.min + vec2(left, ((line.height() - LINE) / 2.0).floor()), words, line.width() - left - 2.0, ink);
    }

    pub fn tabs(&self, area: Rect, titles: &[&str], chosen: &mut usize) {
        let places = self.skin.tab_areas(area, titles);
        let (mut over, mut focus) = (None, None);
        for (index, title) in titles.iter().enumerate() {
            let response = self.ui.interact(places[index], Id::unique(("tab", index)), Sense::click());
            response.widget_info(|| WidgetInfo::selected(Role::Button, true, index == *chosen, *title));
            if response.clicked() || response.is_pointer_button_down_on() {
                *chosen = index;
            }
            over = over.or(response.hovered().then_some(index));
            focus = focus.or(response.has_focus().then_some(index));
        }
        self.skin.tabs(self.ui.painter(), area, Strip { places: &places, titles, chosen: *chosen, over, focus });
    }

    pub fn list(&mut self, name: &str, area: Rect, lines: &[(String, Tag, bool)], chosen: &mut Option<usize>, top: &mut i32) {
        let (item, bar, sheet) = (self.skin.metrics().item, self.skin.metrics().bar, self.skin.metrics().sheet);
        self.skin.sheet(self.ui.painter(), area, false, self.enabled);
        let mut inside = area.shrink(sheet);
        let shown = (inside.height() / item) as i32;
        if lines.len() as i32 > shown {
            self.scrollbar(name, inside.with_min_x(inside.right() - bar), top, lines.len() as i32, shown);
            inside.max.x -= bar;
            self.wheel(name, area, item, top);
        }
        *top = (*top).clamp(0, (lines.len() as i32 - shown).max(0));
        for row in 0..shown as usize {
            let index = *top as usize + row;
            let Some((words, tag, live)) = lines.get(index) else { break };
            let line = Rect::from_min_size(inside.min + vec2(0.0, row as f32 * item), vec2(inside.width(), item));
            let response = self.touch(&format!("{name} row {row}"), line, Sense::click());
            response.widget_info(|| WidgetInfo::selected(Role::Button, self.enabled, *chosen == Some(index), words));
            if response.clicked() || response.is_pointer_button_down_on() {
                *chosen = Some(index);
            }
            let picked = *chosen == Some(index) && self.enabled;
            self.skin.line(self.ui.painter(), line, picked, self.feel(&response).over);
            let left = self.skin.metrics().pad;
            let shift = self.skin.swatch(self.ui.painter(), line.min + vec2(left, ((item - LINE) / 2.0).floor()), *tag, self.enabled && *live);
            self.row(line, left + shift, words, if picked { Ink::Picked } else if *live { Ink::Plain } else { Ink::Faded });
        }
    }

    pub fn pane(&self, area: Rect, index: usize, words: &str) {
        self.skin.pane(self.ui.painter(), area, index, words);
    }

    pub fn tip(&self, id: Id, lines: &[Tagged], at: Pos2, within: Rect) {
        let [wide, tall, line] = self.skin.metrics().tip;
        let width = lines.iter().map(|l| self.skin.width(&l.0)).fold(0.0, f32::max) + wide;
        let size = vec2(width, lines.len() as f32 * line + tall);
        let corner = pos2((at.x + 2.0).min(within.right() - size.x), if at.y + 20.0 + size.y > within.bottom() { (at.y - size.y - 2.0).max(within.top()) } else { at.y + 20.0 });
        egui::Area::new(id).order(Order::Tooltip).fixed_pos(corner.round()).interactable(false).constrain(false).show(self.ui.ctx(), |ui| {
            let area = Rect::from_min_size(corner.round(), size);
            let _ = ui.allocate_rect(area, Sense::hover());
            ui.set_clip_rect(ui.ctx().content_rect());
            self.skin.tip(ui.painter(), area, lines);
        });
    }
}
