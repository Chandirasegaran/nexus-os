//! Every fixed text, in English and Tamil.

pub struct Words {
    pub disk_password: &'static str,
    pub wrong_password: &'static str,
    pub caps_lock: &'static str,
    pub unlocking: &'static str,
    pub keyboard: &'static str,
    pub shutting_down: &'static str,
    pub restarting: &'static str,
    pub writing_files: &'static str,
    pub turning_off: &'static str,
    pub restarting_now: &'static str,
    /// `{name}`, `{elapsed}`, `{limit}`.
    pub waiting: &'static str,
    pub waiting_no_limit: &'static str,
    pub update: &'static str,
    pub keep_on: &'static str,
    /// `{name}`: a unit without its own line.
    pub stopping: &'static str,
}

pub const ENGLISH: Words = Words {
    disk_password: "Disk password",
    wrong_password: "Wrong password",
    caps_lock: "Caps Lock is on",
    unlocking: "Unlocking…",
    keyboard: "Keyboard",
    shutting_down: "Shutting down",
    restarting: "Restarting",
    writing_files: "Writing files to disk",
    turning_off: "Turning off",
    restarting_now: "Restarting now",
    waiting: "Waiting for {name}, {elapsed} of {limit} seconds",
    waiting_no_limit: "Waiting for {name}, {elapsed} seconds",
    update: "Installing update {number} of {total}",
    keep_on: "Do not turn off the computer",
    stopping: "Stopping {name}",
};

pub const TAMIL: Words = Words {
    disk_password: "வட்டு கடவுச்சொல்",
    wrong_password: "தவறான கடவுச்சொல்",
    caps_lock: "Caps Lock இயக்கத்தில் உள்ளது",
    unlocking: "திறக்கப்படுகிறது…",
    keyboard: "விசைப்பலகை",
    shutting_down: "அணைக்கப்படுகிறது",
    restarting: "மறுதொடக்கம் ஆகிறது",
    writing_files: "கோப்புகள் வட்டில் எழுதப்படுகின்றன",
    turning_off: "கணினி அணைகிறது",
    restarting_now: "இப்போது மீண்டும் தொடங்குகிறது",
    waiting: "{name} முடியக் காத்திருக்கிறது, {limit} நொடியில் {elapsed}",
    waiting_no_limit: "{name} முடியக் காத்திருக்கிறது, {elapsed} நொடி",
    update: "புதுப்பிப்பு {number}/{total} நிறுவப்படுகிறது",
    keep_on: "கணினியை அணைக்க வேண்டாம்",
    stopping: "{name} நிறுத்தப்படுகிறது",
};

pub fn words() -> &'static Words {
    if super::tamil() { &TAMIL } else { &ENGLISH }
}
