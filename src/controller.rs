use crate::config::Config;
use crate::model::JournalEntry;

use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, MouseEventKind,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    layout::{Alignment, Constraint, Direction, Layout, Position, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, Borders, Cell, Paragraph, Row, Scrollbar, ScrollbarOrientation, ScrollbarState,
        Table, TableState, Wrap,
    },
};
use std::io::{self, Stdout};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use jiff::{Timestamp, tz::TimeZone};
use std::time::Duration;

use arboard::Clipboard;

pub struct Controller {
    config: Config,
    clipboard: Option<Clipboard>,
    search_query: String,
    is_searching: bool,
    global_filter: Arc<Mutex<Option<String>>>,
    logs: Vec<JournalEntry>,
    filtered_logs: Vec<JournalEntry>,
    sorted_indices: Vec<usize>,
    dirty: bool,
    rx: Receiver<JournalEntry>,
    table_state: TableState,
    scroll_state: ScrollbarState,
    table_area: Rect,
    sort_column: Option<usize>,
    autofollow: bool,
}

enum LoopAction {
    Continue { should_render: bool },
    Quit,
}

// ============================================================================
//                          SEARCH QUERY PARSER
// ============================================================================

//TODO: make it non-case-sensitive (std's contains() isn't ... )

// Should we move that in model.rs?
enum SearchQueryProperty<'a> {
    Timestamp(&'a str),
    Hostname(&'a str),
    Unit(&'a str),
    Process(&'a str),
    Message(&'a str),
}

impl<'a> SearchQueryProperty<'a> {
    fn parse_all(query: &'a str) -> Option<Vec<Self>> {
        if query.trim().is_empty() {
            return Some(Vec::new());
        }

        query
            .split(',')
            .map(|part| {
                let part = part.trim();
                let (key, val) = part.split_once(':')?;
                let clean_val = val.trim().trim_matches(|c| c == '\'' || c == '"');

                if clean_val.is_empty() {
                    return None;
                }

                match key.trim() {
                    "message" => Some(Self::Message(clean_val)),
                    "process" => Some(Self::Process(clean_val)),
                    "unit" => Some(Self::Unit(clean_val)),
                    "timestamp" => Some(Self::Timestamp(clean_val)),
                    "hostname" => Some(Self::Hostname(clean_val)),
                    _ => None,
                }
            })
            .collect()
    }

    fn matches(
        &self,
        message: &str,
        process: Option<&str>,
        unit: Option<&str>,
        hostname: Option<&str>,
        timestamp: &str,
    ) -> bool {
        match self {
            Self::Message(msg) => message.contains(msg),
            Self::Process(proc) => process.unwrap_or("").contains(proc),
            Self::Unit(systemd_unit) => unit.unwrap_or("").contains(systemd_unit),
            Self::Hostname(host) => hostname.unwrap_or("").contains(host),
            Self::Timestamp(ts) => format_entry_timestamp(timestamp).contains(ts),
        }
    }
}

pub fn matches_search_query(
    message: &str,
    process: Option<&str>,
    unit: Option<&str>,
    hostname: Option<&str>,
    timestamp: &str,
    query: &str,
) -> bool {
    match SearchQueryProperty::parse_all(query) {
        Some(properties) => properties
            .iter()
            .all(|prop| prop.matches(message, process, unit, hostname, timestamp)),
        None => message.contains(query),
    }
}

fn format_entry_timestamp(entry_ts: &str) -> String {
    entry_ts
        .parse::<i64>()
        .ok()
        .and_then(|us| Timestamp::from_microsecond(us).ok())
        .map(|ts| {
            ts.to_zoned_datetime(TimeZone::system())
                .strftime("%d.%m.%Y %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| "unknown".to_string())
}

// ============================================================================
//                          SEARCH QUERY PARSER
// ============================================================================

impl Controller {
    pub fn new(rx: Receiver<JournalEntry>) -> Self {
        Self::with_config(rx, Config::default())
    }

    pub fn with_config(rx: Receiver<JournalEntry>, config: Config) -> Self {
        Self {
            config,
            clipboard: Clipboard::new().ok(),
            search_query: String::new(),
            is_searching: false,
            global_filter: Arc::new(Mutex::new(None)),
            logs: Vec::new(),
            filtered_logs: Vec::new(),
            sorted_indices: Vec::new(),
            dirty: false,
            rx,
            table_state: TableState::default(),
            scroll_state: ScrollbarState::default(),
            table_area: Rect::default(),
            sort_column: None,
            autofollow: false,
        }
    }

    pub fn global_filter(&self) -> Arc<Mutex<Option<String>>> {
        self.global_filter.clone()
    }

    // search globally based on current text
    fn start_global_search(&mut self) {
        if self.search_query.is_empty() {
            return;
        }
        *self.global_filter.lock().unwrap() = Some(self.search_query.clone());
        self.search_query.clear();
        self.logs.clear();
        self.dirty = true;
        while self.rx.try_recv().is_ok() {}
        self.table_state.select(Some(0));
        self.scroll_state = self.scroll_state.position(0);
    }

    // back to last 100
    fn reset_to_local(&mut self) {
        *self.global_filter.lock().unwrap() = None;
        self.search_query.clear();
        self.logs.clear();
        self.dirty = true;
        while self.rx.try_recv().is_ok() {}
        self.table_state.select(Some(0));
        self.scroll_state = self.scroll_state.position(0);
    }

    fn toggle_global(&mut self) {
        if self.global_filter.lock().unwrap().is_some() {
            self.reset_to_local();
        } else {
            self.start_global_search();
        }
    }

    pub fn init(&self) -> Result<Terminal<CrosstermBackend<Stdout>>, Box<dyn std::error::Error>> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
        let backend = CrosstermBackend::new(stdout);
        let terminal = Terminal::new(backend)?;
        Ok(terminal)
    }

    pub fn cleanup(
        &self,
        terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        disable_raw_mode()?;
        execute!(
            terminal.backend_mut(),
            LeaveAlternateScreen,
            DisableMouseCapture
        )?;
        terminal.show_cursor()?;
        Ok(())
    }

    fn sort_indices(&mut self) {
        self.sorted_indices = (0..self.logs.len()).collect();
        let Some(column) = self.sort_column else {
            return;
        };
        let logs = &self.logs;
        self.sorted_indices.sort_by(|&a, &b| {
            let (a, b) = (&logs[a], &logs[b]);
            match column {
                0 => a.timestamp.cmp(&b.timestamp),
                1 => a.systemd_unit.cmp(&b.systemd_unit),
                2 => a.process_name.cmp(&b.process_name),
                _ => a.message.cmp(&b.message),
            }
        });
    }

    fn refresh_filtered_logs(&mut self) {
        if !self.dirty {
            return;
        }
        self.sort_indices();
        let properties = SearchQueryProperty::parse_all(&self.search_query);
        self.filtered_logs = self
            .sorted_indices
            .iter()
            .filter_map(|&i| {
                let log = &self.logs[i];
                let matches = match &properties {
                    Some(properties) => properties.iter().all(|prop| {
                        prop.matches(
                            &log.message,
                            log.process_name.as_deref(),
                            log.systemd_unit.as_deref(),
                            log.hostname.as_deref(),
                            &log.timestamp,
                        )
                    }),
                    None => log.message.contains(&self.search_query),
                };
                matches.then(|| log.clone())
            })
            .collect();
        if self.autofollow {
            self.follow_latest();
        }
        self.dirty = false;
    }

    fn follow_latest(&mut self) {
        let Some(index) = self
            .filtered_logs
            .iter()
            .enumerate()
            .max_by_key(|(_, log)| log.timestamp.parse::<i64>().unwrap_or(i64::MIN))
            .map(|(index, _)| index)
            .or_else(|| self.filtered_logs.len().checked_sub(1))
        else {
            return;
        };
        self.table_state.select(Some(index));
        self.scroll_state = self.scroll_state.position(index);
    }

    fn toggle_autofollow(&mut self) {
        self.autofollow = !self.autofollow;
        if self.autofollow {
            self.follow_latest();
        }
    }

    pub fn draw_table(&mut self, f: &mut Frame, area: Rect) {
        self.refresh_filtered_logs();

        let header_row = Row::new(vec![
            Cell::from("TIMESTAMP"),
            Cell::from("UNIT"),
            Cell::from("PROCESS"),
            Cell::from("MESSAGE"),
        ])
        .style(
            Style::default()
                .bg(self.config.theme.header_bg)
                .fg(self.config.theme.header_fg),
        );

        let widths = [
            Constraint::Length(19),
            Constraint::Length(25),
            Constraint::Length(16),
            Constraint::Fill(1),
        ];

        let rendered_logs_count = self.filtered_logs.len();

        let block = Block::default()
            .title(format!(
                " journald-tui | Showing [{}/{}] logs ",
                rendered_logs_count,
                self.logs.len()
            ))
            .borders(Borders::ALL);

        let table = Table::new(
            //Make rows out of the filtered logs data
            self.filtered_logs.iter().map(|log| {
                // Convert the unix epoch timestamp into human readable one
                let time = format_entry_timestamp(&log.timestamp);

                let unit = log.systemd_unit.as_deref().unwrap_or("unknown");
                let process = log.process_name.as_deref().unwrap_or("unknown");
                let message = &log.message;

                // https://www.rfc-editor.org/info/rfc5424/
                let theme = &self.config.theme;
                let log_style = match log.priority.as_deref() {
                    Some("0" | "1" | "2" | "3") => Style::default().fg(theme.priority_critical_fg),
                    Some("4") => Style::default().fg(theme.priority_warning_fg),
                    _ => Style::default().fg(theme.priority_normal_fg),
                };

                Row::new(vec![
                    Cell::from(time),
                    Cell::from(unit.to_string()),
                    Cell::from(process.to_string()),
                    Cell::from(message.to_string()).style(log_style),
                ])
            }),
            widths,
        )
        .header(header_row)
        .block(block)
        .column_spacing(5)
        .row_highlight_style(Style::default().bg(self.config.theme.selected_bg))
        .highlight_symbol(">> ");

        let table_area = area;
        self.table_area = table_area;

        f.render_stateful_widget(table, table_area, &mut self.table_state);

        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(Some("▲"))
            .end_symbol(Some("▼"));

        f.render_stateful_widget(scrollbar, table_area, &mut self.scroll_state);

        // update the scrollbar according to the count of the logs
        self.scroll_state = self.scroll_state.content_length(rendered_logs_count);
    }

    pub fn draw_metadata(&mut self, f: &mut Frame, area: Rect) {
        let selected_index = self.table_state.selected().unwrap_or(0);
        let Some(log) = self.filtered_logs.get(selected_index) else {
            return;
        };

        // TODO: Add more fields?
        let process = log.process_name.as_deref().unwrap_or("unknown");
        let message = &log.message;
        let pid = log.pid.as_deref().unwrap_or("unknown");
        let hostname = log.hostname.as_deref().unwrap_or("unknown");

        // https://www.rfc-editor.org/info/rfc5424/
        let type_str = match log.priority.as_deref() {
            Some("0") => "Emergency",
            Some("1") => "Alert",
            Some("2") => "Critical",
            Some("3") => "Error",
            Some("4") => "Warning",
            Some("5") => "Notice",
            Some("6") => "Informational",
            Some("7") => "Debug",
            _ => "",
        };

        let connecting_block =
            Block::default().borders(Borders::LEFT | Borders::RIGHT | Borders::BOTTOM);

        let inner_area = connecting_block.inner(area);
        f.render_widget(connecting_block, area);

        let chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(35), Constraint::Percentage(65)])
            .split(inner_area);

        let label_style = Style::default().fg(self.config.theme.metadata_label_fg);

        let metadata = vec![
            Line::from(vec![
                Span::styled("PID: ", label_style),
                Span::raw(pid),
                Span::raw("      "),
                Span::styled("Host: ", label_style),
                Span::raw(hostname),
            ]),
            Line::from(vec![
                Span::styled("Priority: ", label_style),
                Span::raw(type_str),
                Span::raw("     "),
                Span::styled("Process: ", label_style),
                Span::raw(process),
            ]),
        ];
        f.render_widget(Paragraph::new(metadata), chunks[0]);

        let msg_header = Span::styled("Message: ", label_style);
        let msg_body = Span::raw(message);

        // Multiline message
        let message =
            Paragraph::new(Line::from(vec![msg_header, msg_body])).wrap(Wrap { trim: true });

        f.render_widget(message, chunks[1]);
    }

    pub fn draw_status_bar(&mut self, f: &mut Frame, area: Rect) {
        let style = Style::default()
            .bg(self.config.theme.status_bar_bg)
            .fg(self.config.theme.status_bar_fg)
            .add_modifier(Modifier::BOLD);

        let chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(0), Constraint::Length(12)])
            .split(area);

        let follow_state = if self.autofollow { "on" } else { "off" };
        let hints = Paragraph::new(format!(
            " [↑] Up  [↓] Down  [/] Search [g] Global search mode [y] Copy message [f] Autofollow: {follow_state} [q] Quit "
        ))
        .style(style);

        let position = Paragraph::new(format!(
            "[{}/{}]",
            self.table_state.selected().map_or(0, |i| i + 1),
            self.filtered_logs.len()
        ))
        .alignment(Alignment::Right)
        .style(style);

        f.render_widget(hints, chunks[0]);
        f.render_widget(position, chunks[1]);
    }

    pub fn draw_search(&mut self, f: &mut Frame, area: Rect) {
        let text = format!("> {}", self.search_query);
        let status_bar = Paragraph::new(text).block(Block::default());
        f.render_widget(status_bar, area);

        if self.is_searching {
            f.set_cursor_position(Position::new(
                area.x + self.search_query.chars().count() as u16 + 2,
                area.y,
            ));
        }
    }

    fn select_next(&mut self) {
        let count = self.filtered_logs.len();
        if count == 0 {
            return;
        }
        let i = match self.table_state.selected() {
            Some(i) if i + 1 < count => i + 1,
            Some(i) => i,
            None => 0,
        };
        self.table_state.select(Some(i));
        self.scroll_state = self.scroll_state.position(i);
    }

    fn select_previous(&mut self) {
        let i = match self.table_state.selected() {
            Some(i) if i > 0 => i - 1,
            _ => 0,
        };
        self.table_state.select(Some(i));
        self.scroll_state = self.scroll_state.position(i);
    }

    fn column_at(&self, x: u16) -> usize {
        let offset = 1 + if self.table_state.selected().is_some() {
            3
        } else {
            0
        };
        let x = x.saturating_sub(self.table_area.x + offset);
        match x {
            0..=23 => 0,
            24..=53 => 1,
            54..=74 => 2,
            _ => 3,
        }
    }

    // Handle mouse wheel and clicks on the table.
    fn handle_mouse(&mut self, kind: MouseEventKind, column: u16, row: u16) -> bool {
        match kind {
            MouseEventKind::ScrollDown => {
                self.select_next();
                true
            }
            MouseEventKind::ScrollUp => {
                self.select_previous();
                true
            }
            MouseEventKind::Down(_) => {
                if row == self.table_area.y + 1 {
                    self.sort_column = Some(self.column_at(column));
                    self.dirty = true;
                    self.table_state.select(Some(0));
                    self.scroll_state = self.scroll_state.position(0);
                    return true;
                }
                let first_row = self.table_area.y + 2;
                if row < first_row || row >= self.table_area.bottom().saturating_sub(1) {
                    return false;
                }
                let index = self.table_state.offset() + (row - first_row) as usize;
                if index < self.filtered_logs.len() {
                    self.table_state.select(Some(index));
                    self.scroll_state = self.scroll_state.position(index);
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    // Returns a `LoopAction` enum
    // Continue -> the event loop continues and passes render state
    // Quit -> user pressed `q`, breaks the event loop.
    fn handle_keystrokes(&mut self, key: KeyEvent) -> LoopAction {
        //Search mode
        if self.is_searching {
            match key.code {
                KeyCode::Char(c) => {
                    self.search_query.push(c);
                    self.dirty = true;
                    self.table_state.select(Some(0));
                    self.scroll_state = self.scroll_state.position(0);
                    LoopAction::Continue {
                        should_render: true,
                    }
                }
                KeyCode::Backspace => {
                    self.search_query.pop();
                    self.dirty = true;
                    self.table_state.select(Some(0));
                    self.scroll_state = self.scroll_state.position(0);
                    LoopAction::Continue {
                        should_render: true,
                    }
                }
                KeyCode::Enter => {
                    // we'll implement searching here
                    self.is_searching = false;
                    LoopAction::Continue {
                        should_render: true,
                    }
                }
                KeyCode::Esc => {
                    self.search_query.clear();
                    self.dirty = true;
                    self.is_searching = false;
                    self.table_state.select(Some(0));
                    self.scroll_state = self.scroll_state.position(0);
                    LoopAction::Continue {
                        should_render: true,
                    }
                }
                _ => LoopAction::Continue {
                    should_render: false,
                },
            }
        } else {
            match key.code {
                KeyCode::Char('q') => LoopAction::Quit,
                KeyCode::Char('g') => {
                    self.toggle_global();
                    LoopAction::Continue {
                        should_render: true,
                    }
                }
                KeyCode::Char('y') => {
                    // Set the clipboard's text to the selected log's message
                    if let Some(clipboard) = &mut self.clipboard
                        && let Some(log) = self
                            .filtered_logs
                            .get(self.table_state.selected().unwrap_or(0))
                    {
                        let _ = clipboard.set_text(log.message.clone());
                    }

                    LoopAction::Continue {
                        should_render: false,
                    }
                }
                KeyCode::Char('/') => {
                    // delete the old query
                    self.search_query.clear();
                    self.dirty = true;
                    self.is_searching = true;
                    self.table_state.select(Some(0));
                    self.scroll_state = self.scroll_state.position(0);
                    LoopAction::Continue {
                        should_render: true,
                    }
                }
                KeyCode::Char('f') => {
                    self.toggle_autofollow();
                    LoopAction::Continue {
                        should_render: true,
                    }
                }
                KeyCode::Down => {
                    self.select_next();
                    LoopAction::Continue {
                        should_render: true,
                    }
                }
                KeyCode::Up => {
                    self.select_previous();
                    LoopAction::Continue {
                        should_render: true,
                    }
                }
                _ => LoopAction::Continue {
                    should_render: false,
                },
            }
        }
    }

    pub fn run(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        // we don't wanna render all the time
        let mut should_render = true;

        loop {
            let mut logs_changed = false;
            while let Ok(entry) = self.rx.try_recv() {
                self.logs.push(entry);
                // Maybe we should parse that with clap-rs
                // and make 100 default if argument is not provided
                if self.global_filter.lock().unwrap().is_none()
                    && self.logs.len() > 100
                    && let Some((oldest, _)) = self
                        .logs
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, log)| log.timestamp.parse::<i64>().unwrap_or(0))
                {
                    self.logs.remove(oldest);
                }
                logs_changed = true;
                should_render = true;
            }
            if logs_changed {
                self.dirty = true;
            }

            if should_render {
                terminal.draw(|f| {
                    let size = f.area();

                    //The table will be 33 rows (for 30 entries), so that the left out space can
                    //be used for other stuff, like metadata when clicked on
                    //some log
                    let chunks = Layout::default()
                        .direction(Direction::Vertical)
                        .constraints([
                            Constraint::Percentage(70),
                            Constraint::Length(3),
                            Constraint::Min(0),
                            Constraint::Length(1),
                            Constraint::Length(1),
                        ])
                        .split(size);

                    // 0 - table
                    // 1 - metadata
                    // 2 - space that we'll use up for something
                    // 3 - status bar
                    // 4 - search(?)

                    self.draw_table(f, chunks[0]);
                    self.draw_metadata(f, chunks[1]);
                    self.draw_status_bar(f, chunks[3]);
                    if self.is_searching {
                        self.draw_search(f, chunks[4]);
                    }
                })?;
                should_render = false;
            }

            if event::poll(Duration::from_millis(50))? {
                match event::read()? {
                    Event::Key(key) => match self.handle_keystrokes(key) {
                        LoopAction::Quit => break,
                        LoopAction::Continue {
                            should_render: render,
                        } => {
                            should_render = render;
                        }
                    },
                    Event::Mouse(mouse) => {
                        should_render = self.handle_mouse(mouse.kind, mouse.column, mouse.row);
                    }
                    Event::Resize(_, _) => {
                        terminal.autoresize()?;
                        terminal.clear()?;
                        should_render = true;
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
}
