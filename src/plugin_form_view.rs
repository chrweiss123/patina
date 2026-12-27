// SPDX-License-Identifier: GPL-3.0-or-later
// stub: replaced by p22-forms
//! The view of a form in a plugin sidebar (built on the branch of the forms).

use iced::Element;

use crate::plugin::form::{Form, FormMsg, FormState};

pub fn view<'a>(_form: &'a Form, _state: &'a FormState) -> Element<'a, FormMsg> {
    iced::widget::Space::new().into()
}
