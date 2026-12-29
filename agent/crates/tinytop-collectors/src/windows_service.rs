//! Read-only, local service status independent of Windows language and code page.

use ::windows::{
    Win32::{
        Foundation::ERROR_SERVICE_DOES_NOT_EXIST,
        System::Services::{
            OpenSCManagerW, OpenServiceW, QueryServiceStatus, SC_MANAGER_CONNECT,
            SERVICE_CONTINUE_PENDING, SERVICE_PAUSE_PENDING, SERVICE_PAUSED, SERVICE_QUERY_STATUS,
            SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE,
            SERVICE_STOP_PENDING, SERVICE_STOPPED,
        },
    },
    core::{HRESULT, HSTRING, Owned, PCWSTR},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    Running,
    Stopped,
    Transitioning,
    Missing,
    Inaccessible,
    Unknown,
}

fn classify(state: SERVICE_STATUS_CURRENT_STATE) -> ServiceState {
    match state {
        SERVICE_RUNNING => ServiceState::Running,
        SERVICE_STOPPED | SERVICE_PAUSED => ServiceState::Stopped,
        SERVICE_START_PENDING
        | SERVICE_STOP_PENDING
        | SERVICE_PAUSE_PENDING
        | SERVICE_CONTINUE_PENDING => ServiceState::Transitioning,
        _ => ServiceState::Unknown,
    }
}

fn open_error(code: HRESULT) -> ServiceState {
    if code == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() {
        ServiceState::Missing
    } else {
        ServiceState::Inaccessible
    }
}

/// Blocking call. Callers must bound concurrent work and time waiting for a result.
pub fn query(name: &str) -> ServiceState {
    // Win32 service keys allow up to 256 characters and no path separators.
    if name.is_empty() || name.contains(['\0', '/', '\\']) || name.encode_utf16().count() > 256 {
        return ServiceState::Unknown;
    }
    let name = HSTRING::from(name);
    // SAFETY: null selects the local machine and the active database. Each
    // successful call returns a fresh SC_HANDLE, transferred once into Owned
    // so CloseServiceHandle also runs on every early return.
    let manager =
        match unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) } {
            Ok(handle) => unsafe { Owned::new(handle) },
            Err(_) => return ServiceState::Inaccessible,
        };
    // SAFETY: the manager and NUL-terminated name live throughout this call.
    let service = match unsafe { OpenServiceW(*manager, &name, SERVICE_QUERY_STATUS) } {
        Ok(handle) => unsafe { Owned::new(handle) },
        Err(error) => return open_error(error.code()),
    };
    let mut status = SERVICE_STATUS::default();
    // SAFETY: the service remains open and the output points to a writable
    // SERVICE_STATUS for the duration of this synchronous query.
    if unsafe { QueryServiceStatus(*service, &mut status) }.is_err() {
        return ServiceState::Inaccessible;
    }
    classify(status.dwCurrentState)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::windows::Win32::Foundation::ERROR_ACCESS_DENIED;

    #[test]
    fn service_codes_distinguish_transitions_and_access_failures() {
        assert_eq!(classify(SERVICE_RUNNING), ServiceState::Running);
        assert_eq!(classify(SERVICE_STOPPED), ServiceState::Stopped);
        assert_eq!(classify(SERVICE_PAUSED), ServiceState::Stopped);
        for code in [
            SERVICE_START_PENDING,
            SERVICE_STOP_PENDING,
            SERVICE_CONTINUE_PENDING,
            SERVICE_PAUSE_PENDING,
        ] {
            assert_eq!(classify(code), ServiceState::Transitioning);
        }
        assert_eq!(
            classify(SERVICE_STATUS_CURRENT_STATE(0)),
            ServiceState::Unknown
        );
        assert_eq!(
            open_error(ERROR_ACCESS_DENIED.to_hresult()),
            ServiceState::Inaccessible
        );
        assert_eq!(
            open_error(ERROR_SERVICE_DOES_NOT_EXIST.to_hresult()),
            ServiceState::Missing
        );
        assert_eq!(query("EventLog\0more"), ServiceState::Unknown);
    }
}
