//! Draws the [`App`].

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui::Frame;

use circlepost_chat::visible;

use crate::app::{delivery, many_lines, Action, App, Enter, Item, Look};
use crate::text::wrap;

/// Narrower than this, only the list or the right side is on the screen.
const BOTH: u16 = 70;
const LIST: u16 = 28;
/// Most lines of the field for the next message.
const COMPOSE: usize = 5;

const ACCENT: Style = Style::new().fg(Color::Cyan);
const BOLD: Style = Style::new().add_modifier(Modifier::BOLD);
const DIM: Style = Style::new().add_modifier(Modifier::DIM);
const CHOSEN: Style = Style::new().add_modifier(Modifier::REVERSED);
const WARNING: Style = Style::new().fg(Color::Yellow);

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    app.both = area.width >= BOTH;
    let failure = app.failure.as_ref().map(|f| paragraph(f, area.width.into(), WARNING)).unwrap_or_default();
    let below = failure.len().min(3) as u16;
    let [main, failed, keys] = Layout::vertical([Constraint::Min(0), Constraint::Length(below), Constraint::Length(1)]).areas(area);
    frame.render_widget(Paragraph::new(failure), failed);
    frame.render_widget(Paragraph::new(Line::styled(help(app), DIM)), keys);
    if app.both {
        let [list, page] = Layout::horizontal([Constraint::Length(LIST), Constraint::Min(0)]).areas(main);
        let separator = Block::new().borders(Borders::RIGHT).border_style(DIM);
        let inner = separator.inner(list);
        frame.render_widget(separator, list);
        draw_list(frame, app, inner);
        draw_page(frame, app, Rect { x: page.x + 1, width: page.width.saturating_sub(2), ..page });
    } else if app.in_list {
        draw_list(frame, app, main);
    } else {
        draw_page(frame, app, main);
    }
}

fn help(app: &App) -> &'static str {
    if app.in_list {
        return "↑↓ wählen · Enter öffnen · Strg+C beenden";
    }
    match app.focused() {
        Some(Item::Field { enter: Enter::Do(Action::Send(_)), .. }) => "Enter senden · Alt+Enter neue Zeile · Tab weiter · Esc Liste · Bild↑↓ blättern",
        Some(Item::Field { enter: Enter::NewLine, .. }) => "Enter neue Zeile · Tab weiter · Esc Liste · Strg+C beenden",
        Some(Item::Button { .. }) => "Enter ausführen · Tab weiter · Esc Liste · Strg+C beenden",
        _ => "Tab weiter · Esc Liste · Strg+C beenden",
    }
}

fn paragraph(text: &str, width: usize, style: Style) -> Vec<Line<'static>> {
    wrap(text, width).into_iter().map(|l| Line::styled(text[l].to_owned(), style)).collect()
}

fn draw_list(frame: &mut Frame, app: &App, area: Rect) {
    let selected = app.selected();
    let mut lines: Vec<Line> = Vec::new();
    let mut at = 0;
    for (i, (_, title, note)) in app.list().into_iter().enumerate() {
        if i == 2 {
            lines.push(Line::default());
        }
        let unread = note == "Neue Nachrichten";
        let mut style = if unread { BOLD } else { Style::new() };
        let mark = if i == selected { "> " } else { "  " };
        if i == selected {
            at = lines.len();
            style = if app.in_list { style.patch(CHOSEN) } else { style.patch(ACCENT) };
        }
        lines.push(Line::styled(format!("{mark}{title}"), style));
        if !note.is_empty() {
            lines.push(Line::styled(format!("  {}{note}", if unread { "* " } else { "" }), if unread { ACCENT } else { DIM }));
        }
    }
    let [list, network] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(area);
    let first = (at + 2).saturating_sub(list.height.into());
    frame.render_widget(Paragraph::new(lines).scroll((first as u16, 0)), list);
    frame.render_widget(Paragraph::new(Line::styled(app.network(), DIM)), network);
}

/// Some lines, and where the cursor or the chosen button is.
#[derive(Default)]
struct Part {
    lines: Vec<Line<'static>>,
    chosen: Option<usize>,
    cursor: Option<(usize, usize)>,
}

fn part(app: &App, items: &[Item], width: usize) -> Part {
    let mut part = Part::default();
    for item in items {
        let focused = !app.in_list && item.key().is_some() && item.key() == app.focus.as_deref();
        if focused {
            part.chosen = Some(part.lines.len());
        }
        match item {
            Item::Gap => part.lines.push(Line::default()),
            Item::Log => {}
            Item::Text(Look::Code, code) => part.lines.extend([Line::default(), Line::styled(format!("    {code}"), ACCENT.patch(BOLD)), Line::default()]),
            Item::Text(look, text) => {
                let style = match look {
                    Look::Heading => BOLD,
                    Look::Hint => DIM,
                    Look::Warning => WARNING,
                    _ => Style::new(),
                };
                part.lines.extend(paragraph(text, width, style));
            }
            Item::Button { label, busy, .. } => {
                let style = if focused { CHOSEN } else if *busy { DIM } else { ACCENT };
                let label = if *busy { format!("[ {label} … ]") } else { format!("[ {label} ]") };
                part.lines.extend(paragraph(&label, width, style));
            }
            Item::Field { key, label, hint, enter } => {
                if !label.is_empty() {
                    part.lines.push(Line::styled(*label, if focused { ACCENT } else { Style::new() }));
                }
                let field = app.field(key);
                let (lines, (row, column)) = field.lines(app.width);
                let most = if many_lines(enter) { COMPOSE } else { 3 };
                let first = (row + 1).saturating_sub(most);
                if focused {
                    part.chosen = Some(part.lines.len() + row - first);
                    part.cursor = Some((part.lines.len() + row - first, column + 2));
                }
                let mark = Span::styled("> ", if focused { ACCENT } else { DIM });
                if field.text().is_empty() {
                    part.lines.push(Line::from(vec![mark, Span::styled(*hint, DIM)]));
                } else {
                    for (i, line) in lines.into_iter().enumerate().skip(first).take(most) {
                        let mark = if i == 0 { mark.clone() } else { Span::raw("  ") };
                        part.lines.push(Line::from(vec![mark, Span::raw(line.to_owned())]));
                    }
                }
            }
        }
    }
    part
}

fn draw_page(frame: &mut Frame, app: &mut App, area: Rect) {
    let width = usize::from(area.width).max(1);
    // The mark before it and the cursor after its last letter.
    app.width = width.saturating_sub(3).max(1);
    let [title, _, area] = Layout::vertical([Constraint::Length(1), Constraint::Length(1), Constraint::Min(0)]).areas(area);
    frame.render_widget(Paragraph::new(Line::styled(app.title(), BOLD)), title);
    let items = app.items();
    let Some(log) = items.iter().position(|i| *i == Item::Log) else {
        let part = part(app, &items, width);
        show(frame, part, area);
        return;
    };
    let (above, below) = (part(app, &items[..log], width), part(app, &items[log + 1..], width));
    // A small screen shows the field before the messages.
    let small = |part: &Part| part.lines.len().min(area.height.into()) as u16;
    let rows = [Constraint::Length(small(&above)), Constraint::Min(0), Constraint::Length(small(&below))];
    let [top, middle, bottom] = Layout::vertical(rows).areas(area);
    show(frame, above, top);
    draw_log(frame, app, middle);
    show(frame, below, bottom);
}

/// As much as fits, with the chosen line among it.
fn show(frame: &mut Frame, part: Part, area: Rect) {
    let height = usize::from(area.height);
    if height == 0 {
        return;
    }
    let first = part.chosen.map_or(0, |chosen| (chosen + 2).min(part.lines.len()).saturating_sub(height).min(chosen));
    frame.render_widget(Paragraph::new(part.lines).scroll((first as u16, 0)), area);
    if let Some((row, column)) = part.cursor.filter(|(row, _)| *row >= first && *row < first + height) {
        frame.set_cursor_position((area.x + (column as u16).min(area.width.saturating_sub(1)), area.y + (row - first) as u16));
    }
}

fn draw_log(frame: &mut Frame, app: &mut App, area: Rect) {
    let width = usize::from(area.width).max(1);
    let mut lines = Vec::new();
    for message in app.messages() {
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        let (name, style) = if message.own { ("Du".to_owned(), ACCENT.patch(BOLD)) } else { (app.sender(message), BOLD) };
        let mut head = vec![Span::styled(name, style)];
        if message.own {
            head.push(Span::styled(format!(" · {}", delivery(message.delivery)), DIM));
        }
        lines.push(Line::from(head));
        match &message.text {
            None => lines.push(Line::styled("Diese Nachricht ist kein Text.", DIM)),
            Some(text) => {
                for line in text.split('\n') {
                    lines.extend(paragraph(&visible(&line.replace('\t', " ")), width, Style::new()));
                }
            }
        }
    }
    let height = usize::from(area.height);
    let hidden = lines.len().saturating_sub(height);
    app.page = height;
    app.scrolled = app.scrolled.min(hidden);
    let first = hidden - app.scrolled;
    let shown: Vec<Line> = lines.into_iter().skip(first).take(height).collect();
    frame.render_widget(Paragraph::new(shown), area);
}
