use serde::{Deserialize, Serialize};

use crate::channel::Channel;

/// Which of an interface's inputs are armed and what they're called,
/// like a recorder-mixer's scene. Saved as a template's `channels`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Scene {
    channels: Vec<Channel>,
}

impl Scene {
    /// Every input unarmed and unlabeled.
    pub fn blank(input_count: u16) -> Self {
        Scene {
            channels: (0..input_count).map(Channel::new).collect(),
        }
    }

    pub fn channels(&self) -> &[Channel] {
        &self.channels
    }

    pub fn armed(&self) -> impl Iterator<Item = &Channel> + '_ {
        self.channels.iter().filter(|c| c.armed)
    }

    pub fn toggle_armed(&mut self, index: u16) {
        if let Some(channel) = self.channels.get_mut(index as usize) {
            channel.armed = !channel.armed;
        }
    }

    pub fn set_label(&mut self, index: u16, label: Option<String>) {
        if let Some(channel) = self.channels.get_mut(index as usize) {
            channel.label = label;
        }
    }

    /// Takes `other`'s arming and labels for every input it has, adding
    /// inputs this scene doesn't have yet.
    pub fn merge(&mut self, other: &Scene) {
        for from in &other.channels {
            let index = from.index as usize;
            while self.channels.len() <= index {
                self.channels.push(Channel::new(self.channels.len() as u16));
            }
            self.channels[index].label = from.label.clone();
            self.channels[index].armed = from.armed;
        }
    }

    /// Takes `other`'s arming and labels for the inputs this scene has.
    /// Inputs it doesn't have are left out.
    pub fn apply(&mut self, other: &Scene) {
        for from in &other.channels {
            if let Some(channel) = self.channels.get_mut(from.index as usize) {
                channel.label = from.label.clone();
                channel.armed = from.armed;
            }
        }
    }
}

#[cfg(test)]
impl Scene {
    pub(crate) fn fixture(channels: Vec<Channel>) -> Self {
        Scene { channels }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_has_every_input_unarmed() {
        let scene = Scene::blank(3);
        assert_eq!(scene.channels().len(), 3);
        assert_eq!(scene.armed().count(), 0);
    }

    #[test]
    fn apply_copies_arming_and_labels_for_inputs_it_has() {
        let mut scene = Scene::blank(2);
        let from = Scene::fixture(vec![
            Channel::fixture(1, Some("Bass"), true),
            Channel::fixture(5, Some("Keys"), true),
        ]);

        scene.apply(&from);

        assert_eq!(
            scene,
            Scene::fixture(vec![
                Channel::new(0),
                Channel::fixture(1, Some("Bass"), true),
            ])
        );
    }

    #[test]
    fn a_changed_label_makes_scenes_differ() {
        let mut scene = Scene::blank(2);
        let saved = scene.clone();
        assert_eq!(scene, saved);

        scene.set_label(0, Some("Kick".into()));
        assert_ne!(scene, saved);
    }
}
