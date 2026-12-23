use shared::{Device, Kind};

/// The computer `cup` is on.
pub fn this_one() -> Device {
    Device::new(&gethostname::gethostname().to_string_lossy(), kind())
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn kind() -> Kind {
    use windows_sys::Win32::System::Power::{
        POWER_PLATFORM_ROLE_V2, PlatformRoleMobile, PlatformRoleSlate, PowerDeterminePlatformRoleEx,
    };

    // SAFETY: it takes a version number and gives back a number.
    let role = unsafe { PowerDeterminePlatformRoleEx(POWER_PLATFORM_ROLE_V2) };
    if [PlatformRoleMobile, PlatformRoleSlate].contains(&role) {
        Kind::Laptop
    } else {
        Kind::Pc
    }
}

#[cfg(unix)]
fn kind() -> Kind {
    // The numbers the makers of computers agreed on for what opens, folds or is carried.
    const CARRIED: [&str; 8] = ["8", "9", "10", "11", "14", "30", "31", "32"];
    let made_as = std::fs::read_to_string("/sys/class/dmi/id/chassis_type").unwrap_or_default();
    if CARRIED.contains(&made_as.trim()) {
        Kind::Laptop
    } else {
        Kind::Pc
    }
}
