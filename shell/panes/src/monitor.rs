//! The readings of the metrics pill and of the Customise page.

/// One reading of the metrics pill, in the order the QML lists them (`SystemMetrics.monitorNames`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Monitor {
    Cpu,
    Memory,
    Receive,
    Send,
    Temperature,
    Load,
    Swap,
    DiskRead,
    DiskWrite,
}

impl Monitor {
    /// Every monitor, in the order of the customise page and of the bar.
    pub const ALL: [Monitor; 9] = [
        Monitor::Cpu,
        Monitor::Memory,
        Monitor::Receive,
        Monitor::Send,
        Monitor::Temperature,
        Monitor::Load,
        Monitor::Swap,
        Monitor::DiskRead,
        Monitor::DiskWrite,
    ];

    /// The name the configuration gives it (the keys of `monitors.ini`).
    pub fn name(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Memory => "memory",
            Self::Receive => "receive",
            Self::Send => "send",
            Self::Temperature => "temperature",
            Self::Load => "load",
            Self::Swap => "swap",
            Self::DiskRead => "diskRead",
            Self::DiskWrite => "diskWrite",
        }
    }

    /// The monitor a name stands for.
    pub fn named(name: &str) -> Option<Monitor> {
        Self::ALL.into_iter().find(|monitor| monitor.name() == name)
    }
}

/// The monitors shown when the configuration names none (`monitors.ini`'s defaults).
pub const DEFAULT_MONITORS: [Monitor; 2] = [Monitor::Cpu, Monitor::Memory];
