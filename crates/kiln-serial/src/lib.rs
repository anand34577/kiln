//! Serial port sessions, port arbitration and Arduino-compatible plot parsing.

pub mod error;
pub mod identity;
pub mod plotter;
pub mod service;

pub use error::{Result, SerialError};
pub use plotter::{parse_plot_line, PlotBuffer, PlotFrame};
pub use service::{available_ports, PortArbiter, SerialPortInfo, SerialService, SerialSession};
