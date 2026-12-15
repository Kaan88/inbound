use serde_json::{Value, json};

// Provider::table order: Name, Type, Status, Size, Files, Added, Exp.
const DEFAULT: [f32; 7] = [126., 66., 150., 74., 44., 86., 64.];
const MIN: [f32; 7] = [80., 44., 64., 40., 36., 60., 40.];

#[derive(Default)]
pub struct ProviderLayout {
    pub sort: Option<(usize, bool)>,
    hidden: [bool; 7],
    widths: [Option<f32>; 7],
}

impl ProviderLayout {
    pub fn visible(&self, index: usize) -> bool {
        self.hidden.get(index) == Some(&false)
    }

    pub fn toggle(&mut self, index: usize) {
        if index == 0 || index >= DEFAULT.len() {
            return;
        }
        self.hidden[index] ^= true;
        if self.hidden[index] && self.sort.is_some_and(|(i, _)| i == index) {
            self.sort = None;
        }
    }

    pub fn widths(&self, available: f32) -> [f32; 7] {
        let mut widths = std::array::from_fn(|i| {
            if self.hidden[i] {
                0.
            } else {
                self.widths[i].unwrap_or(DEFAULT[i])
            }
        });
        let space = (available - 6.).max(0.);
        for i in [6, 5, 1, 4, 3, 2] {
            if widths.iter().sum::<f32>() > space {
                widths[i] = 0.;
            }
        }
        let fill = if self.widths[0].is_none() {
            0
        } else {
            widths.iter().rposition(|w| *w > 0.).unwrap_or(0)
        };
        widths[fill] = (space - (widths.iter().sum::<f32>() - widths[fill])).max(0.);
        widths
    }

    pub fn resize(&mut self, index: usize, available: f32, delta: f32) -> bool {
        if !self.visible(index) || !delta.is_finite() {
            return false;
        }
        let widths = self.widths(available);
        if widths[index] == 0. {
            return false;
        }
        self.widths[index] = Some((widths[index] + delta).clamp(MIN[index], 2000.));
        true
    }

    pub fn reset_column(&mut self, index: usize) {
        if let Some(w) = self.widths.get_mut(index) {
            *w = None;
        }
    }

    pub fn layout(&self) -> Value {
        json!({"version":1,"widths":self.widths,"hidden":self.hidden,"sort":self.sort})
    }

    pub fn restore_layout(&mut self, value: &Value) -> bool {
        let Ok(widths) = serde_json::from_value::<[Option<f32>; 7]>(value["widths"].clone()) else {
            return false;
        };
        let Ok(hidden) = serde_json::from_value::<[bool; 7]>(value["hidden"].clone()) else {
            return false;
        };
        let Ok(sort) = serde_json::from_value::<Option<(usize, bool)>>(value["sort"].clone())
        else {
            return false;
        };
        if value["version"] != 1
            || value.get("sort").is_none()
            || hidden[0]
            || sort.is_some_and(|(i, _)| hidden.get(i) != Some(&false))
            || widths
                .iter()
                .enumerate()
                .any(|(i, w)| w.is_some_and(|v| !(MIN[i]..=2000.).contains(&v)))
        {
            return false;
        }
        *self = Self {
            widths,
            hidden,
            sort,
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn responsive_widths_never_overwrite_saved_choices() {
        let mut table = ProviderLayout::default();
        table.toggle(1);
        table.sort = Some((3, true));
        assert!(table.resize(2, 900., 20.));
        let mut saved = table.layout();
        let mut restored = ProviderLayout::default();
        assert!(restored.restore_layout(&saved));
        assert_eq!(restored.widths(150.)[2], 0.);
        assert_eq!(restored.widths(900.)[2], 170.);
        assert_eq!(restored.widths(900.)[1], 0.);
        saved["sort"] = json!([8, false]);
        assert!(!restored.restore_layout(&saved));
        assert_eq!(restored.sort, Some((3, true)));
        restored.toggle(3);
        assert!(restored.sort.is_none());
        restored.reset_column(2);
        assert_eq!(restored.widths(900.)[2], 150.);
    }
}
