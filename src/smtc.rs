use std::ffi::c_void;

use windows::core::{factory, Ref, HSTRING};
use windows::Foundation::TypedEventHandler;
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
    SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;

use crate::tray::set_smtc_active;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtcAction {
    Play,
    Pause,
    Next,
    Prev,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtcStatus {
    Playing,
    Paused,
    Stopped,
}

pub struct SmtcHandle {
    controls: SystemMediaTransportControls,
    token: i64,
}

impl SmtcHandle {
    pub fn new<F>(hwnd: isize, cb: F) -> Option<Self>
    where
        F: Fn(SmtcAction) + Send + Sync + 'static,
    {
        if hwnd == 0 {
            return None;
        }
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let interop: ISystemMediaTransportControlsInterop =
                factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()
                    .ok()?;
            let controls: SystemMediaTransportControls = interop
                .GetForWindow(HWND(hwnd as *mut c_void))
                .ok()?;

            controls.SetIsEnabled(true).ok()?;
            controls.SetIsPlayEnabled(true).ok()?;
            controls.SetIsPauseEnabled(true).ok()?;
            controls.SetIsNextEnabled(true).ok()?;
            controls.SetIsPreviousEnabled(true).ok()?;
            controls.SetIsStopEnabled(true).ok()?;
            let _ = controls.SetPlaybackStatus(MediaPlaybackStatus::Stopped);

            let handler = TypedEventHandler::<
                SystemMediaTransportControls,
                SystemMediaTransportControlsButtonPressedEventArgs,
            >::new(move |_sender, args: Ref<'_, SystemMediaTransportControlsButtonPressedEventArgs>| {
                if let Some(a) = args.as_ref() {
                    if let Ok(btn) = a.Button() {
                        let mapped = match btn {
                            SystemMediaTransportControlsButton::Play => Some(SmtcAction::Play),
                            SystemMediaTransportControlsButton::Pause => Some(SmtcAction::Pause),
                            SystemMediaTransportControlsButton::Next => Some(SmtcAction::Next),
                            SystemMediaTransportControlsButton::Previous => Some(SmtcAction::Prev),
                            SystemMediaTransportControlsButton::Stop => Some(SmtcAction::Stop),
                            _ => None,
                        };
                        if let Some(action) = mapped {
                            cb(action);
                        }
                    }
                }
                Ok(())
            });
            let token = controls.ButtonPressed(&handler).ok()?;
            set_smtc_active(true);
            Some(Self { controls, token })
        }
    }

    pub fn set_metadata(&self, title: &str, artist: &str) {
        let Ok(updater) = self.controls.DisplayUpdater() else {
            return;
        };
        let _ = updater.SetType(MediaPlaybackType::Music);
        if let Ok(props) = updater.MusicProperties() {
            let _ = props.SetTitle(&HSTRING::from(title));
            let _ = props.SetArtist(&HSTRING::from(artist));
        }
        let _ = updater.Update();
    }

    pub fn set_status(&self, status: SmtcStatus) {
        let mapped = match status {
            SmtcStatus::Playing => MediaPlaybackStatus::Playing,
            SmtcStatus::Paused => MediaPlaybackStatus::Paused,
            SmtcStatus::Stopped => MediaPlaybackStatus::Stopped,
        };
        let _ = self.controls.SetPlaybackStatus(mapped);
    }

    pub fn clear(&self) {
        let _ = self.controls.SetPlaybackStatus(MediaPlaybackStatus::Stopped);
        if let Ok(updater) = self.controls.DisplayUpdater() {
            let _ = updater.ClearAll();
            let _ = updater.Update();
        }
    }
}

impl Drop for SmtcHandle {
    fn drop(&mut self) {
        set_smtc_active(false);
        let _ = self.controls.RemoveButtonPressed(self.token);
        let _ = self.controls.SetIsEnabled(false);
    }
}
