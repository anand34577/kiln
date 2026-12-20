use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlotFrame {
    pub values: Vec<(String, f64)>,
}

/// Parse the same space/tab/comma and `label:value` forms as the Arduino plotter.
pub fn parse_plot_line(line: &str) -> Option<PlotFrame> {
    let mut values = Vec::new();
    let mut unnamed_index = 1;
    for token in line
        .split([',', '\t', ' ', ';'])
        .filter(|token| !token.is_empty())
    {
        if let Some((label, raw_value)) = token.split_once(':') {
            if let Some(value) = finite(raw_value) {
                if !label.is_empty() {
                    values.push((label.to_string(), value));
                    continue;
                }
            }
        }
        if let Some(value) = finite(token) {
            values.push((format!("value{unnamed_index}"), value));
            unnamed_index += 1;
        }
    }
    (!values.is_empty()).then_some(PlotFrame { values })
}

/// `nan` and `inf` parse as floats but have no place on an axis.
fn finite(text: &str) -> Option<f64> {
    text.parse::<f64>().ok().filter(|value| value.is_finite())
}

/// A bounded in-memory plot history. The UI can decimate only for rendering.
#[derive(Clone, Debug)]
pub struct PlotBuffer {
    frames: VecDeque<PlotFrame>,
    capacity: usize,
}

impl PlotBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            frames: VecDeque::new(),
            capacity: capacity.max(1),
        }
    }

    pub fn push(&mut self, frame: PlotFrame) {
        if self.frames.len() == self.capacity {
            self.frames.pop_front();
        }
        self.frames.push_back(frame);
    }

    pub fn frames(&self) -> &VecDeque<PlotFrame> {
        &self.frames
    }

    /// Every sample as a table: one column per name, empty where a sample has
    /// no value for it.
    pub fn to_csv(&self) -> String {
        let mut names: Vec<&str> = Vec::new();
        for (name, _) in self.frames.iter().flat_map(|frame| &frame.values) {
            if !names.contains(&name.as_str()) {
                names.push(name);
            }
        }
        let quoted: Vec<_> = names
            .iter()
            .map(|name| format!("\"{}\"", name.replace('"', "\"\"")))
            .collect();
        let mut out = format!("sample,{}\n", quoted.join(","));
        for (index, frame) in self.frames.iter().enumerate() {
            out.push_str(&index.to_string());
            for name in &names {
                out.push(',');
                if let Some((_, value)) = frame.values.iter().find(|(own, _)| own == name) {
                    out.push_str(&value.to_string());
                }
            }
            out.push('\n');
        }
        out
    }

    pub fn clear(&mut self) {
        self.frames.clear();
    }

    /// At most `maximum_points` frames spread over the whole history, oldest
    /// first, each with its sample index. The newest frame is always included.
    pub fn decimated(&self, maximum_points: usize) -> Vec<(usize, &PlotFrame)> {
        let step = self.frames.len().div_ceil(maximum_points.max(1)).max(1);
        let mut points: Vec<_> = self.frames.iter().enumerate().rev().step_by(step).collect();
        points.reverse();
        points
    }
}

impl Default for PlotBuffer {
    fn default() -> Self {
        Self::new(1_000_000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_keeps_columns_apart_when_samples_differ() {
        let mut plot = PlotBuffer::new(8);
        for line in ["a:1,b:2", "b:3.5"] {
            plot.push(parse_plot_line(line).unwrap());
        }
        assert_eq!(plot.to_csv(), "sample,\"a\",\"b\"\n0,1,2\n1,,3.5\n");
    }

    #[test]
    fn parses_named_and_unnamed_series() {
        let frame = parse_plot_line("temperature:21.5 42,label:-3.2").unwrap();
        assert_eq!(frame.values[0], ("temperature".into(), 21.5));
        assert_eq!(frame.values[1], ("value1".into(), 42.0));
        assert_eq!(frame.values[2], ("label".into(), -3.2));
    }

    #[test]
    fn ignores_non_numeric_lines() {
        assert!(parse_plot_line("hello world").is_none());
    }

    #[test]
    fn ignores_values_that_cannot_be_plotted() {
        assert!(parse_plot_line("nan inf t:NaN").is_none());
    }

    #[test]
    fn decimation_spans_the_history_and_keeps_the_newest_sample() {
        let mut buffer = PlotBuffer::new(10_000);
        for value in 0..3_999 {
            buffer.push(parse_plot_line(&value.to_string()).unwrap());
        }
        let points = buffer.decimated(2_000);
        assert!(points.len() <= 2_000);
        assert_eq!(points.last().unwrap().0, 3_998);
        assert!(points[0].0 < 2);
    }

    #[test]
    fn history_is_bounded() {
        let mut buffer = PlotBuffer::new(2);
        for value in 0..3 {
            buffer.push(parse_plot_line(&value.to_string()).unwrap());
        }
        assert_eq!(buffer.frames().len(), 2);
        assert_eq!(buffer.frames()[0].values[0].1, 1.0);
    }
}
