// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! What each session has seen of the screens: the last screenshot of each that was sent to it, which tells whether the
//! screen changed where the session clicks.
use gasho_protocol::ScreenSession;

use crate::image::{Frame, Rect};

/// How many screenshots are kept, of about 4 MB each. The one whose session was shown that screen longest ago goes first.
const KEPT: usize = 16;

/// A screen, as one session's.
#[derive(Debug, PartialEq, Eq)]
struct Whose {
    machine: String,
    session_id: String,
    screen: String,
}

impl Whose {
    fn new(session: &ScreenSession, screen: &str) -> Whose {
        Whose {
            machine: session.machine.clone(),
            session_id: session.session_id.clone(),
            screen: screen.to_string(),
        }
    }
}

/// What the image of an answer shows a session: seen once the answer has been sent.
#[derive(Debug)]
pub struct View {
    whose: Whose,
    shot: Frame,
    part: Option<Rect>,
}

impl View {
    /// `shot` is the whole of `screen`, in the screenshot's pixels; `part` is what the image shows of it, when not all.
    pub fn new(session: &ScreenSession, screen: &str, shot: Frame, part: Option<Rect>) -> View {
        View {
            whose: Whose::new(session, screen),
            shot,
            part,
        }
    }
}

/// What a session last saw of a screen.
#[derive(Debug)]
pub enum Last {
    /// Nothing, ever.
    Never,
    /// Something that is kept no more.
    Dropped,
    Shot(Frame),
}

#[derive(Default)]
pub struct Seen {
    /// The one shown last at the end; `None` where the screenshot was dropped.
    screens: Vec<(Whose, Option<Frame>)>,
}

impl Seen {
    pub fn last(&self, session: &ScreenSession, screen: &str) -> Last {
        let whose = Whose::new(session, screen);
        match self.screens.iter().find(|(w, _)| *w == whose) {
            None => Last::Never,
            Some((_, None)) => Last::Dropped,
            Some((_, Some(shot))) => Last::Shot(shot.clone()),
        }
    }

    pub fn add(&mut self, view: View) {
        let View { whose, shot, part } = view;
        let at = self.screens.iter().position(|(w, _)| *w == whose);
        let before = at.map(|i| self.screens.remove(i).1);
        let now = match (part, before) {
            (Some(part), Some(Some(mut seen))) if (seen.width, seen.height) == (shot.width, shot.height) => {
                seen.copy_part(&shot, part);
                Some(seen)
            }
            // Dropped, or of another size: the part cannot be put in it. It stays so, and the session's next click is
            // answered with the whole screen.
            (Some(_), Some(before)) => before,
            (Some(_), None) | (None, _) => Some(shot),
        };
        self.screens.push((whose, now));
        let kept = self.screens.iter().filter(|(_, shot)| shot.is_some()).count();
        if kept > KEPT
            && let Some((_, oldest)) = self.screens.iter_mut().find(|(_, shot)| shot.is_some())
        {
            *oldest = None;
        }
    }
}
