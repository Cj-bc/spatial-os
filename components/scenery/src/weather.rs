//! The weather a scene shows, apart from where it came from.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    Clear,
    PartlyCloudy,
    Cloudy,
    Fog,
    Drizzle,
    Rain,
    Snow,
    Thunderstorm,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weather {
    pub condition: Condition,
    /// Degrees Celsius.
    pub temperature: f32,
    /// 0 to 1.
    pub cloud_cover: f32,
    /// Millimetres per hour.
    pub precipitation: f32,
    /// Metres per second, and degrees clockwise from north that it blows from.
    pub wind_speed: f32,
    pub wind_direction: f32,
    pub is_day: bool,
    /// Seconds east of UTC at the place.
    pub utc_offset: i32,
}

/// What falls from the sky.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fall {
    None,
    Rain,
    Snow,
}

impl Weather {
    /// A typical day of each kind, for tests and previews.
    pub fn sample(condition: Condition) -> Self {
        let (temperature, cloud_cover, precipitation) = match condition {
            Condition::Clear => (24.0, 0.05, 0.0),
            Condition::PartlyCloudy => (19.0, 0.45, 0.0),
            Condition::Cloudy => (15.0, 0.95, 0.0),
            Condition::Fog => (9.0, 1.0, 0.0),
            Condition::Drizzle => (13.0, 0.9, 0.4),
            Condition::Rain => (17.0, 1.0, 3.5),
            Condition::Snow => (-2.0, 1.0, 1.5),
            Condition::Thunderstorm => (22.0, 1.0, 9.0),
        };
        Self {
            condition,
            temperature,
            cloud_cover,
            precipitation,
            wind_speed: 3.0,
            wind_direction: 270.0,
            is_day: true,
            utc_offset: 9 * 3600,
        }
    }

    pub fn fall(&self) -> Fall {
        match self.condition {
            Condition::Snow => Fall::Snow,
            Condition::Drizzle | Condition::Rain | Condition::Thunderstorm => Fall::Rain,
            _ => Fall::None,
        }
    }

    /// How hard it falls, from 0 to 1. Drizzle is light, a storm is heavy.
    pub fn intensity(&self) -> f32 {
        match self.fall() {
            Fall::None => 0.0,
            _ => {
                let base = match self.condition {
                    Condition::Drizzle => 0.25,
                    Condition::Thunderstorm => 0.8,
                    _ => 0.5,
                };
                (base + self.precipitation / 20.0).clamp(0.15, 1.0)
            }
        }
    }

    /// How many clouds a sky of this weather has, from 0 to 1, whatever the cover says:
    /// rain needs clouds to come from.
    pub fn cloudiness(&self) -> f32 {
        let floor = match self.condition {
            Condition::Clear => 0.0,
            Condition::PartlyCloudy => 0.3,
            Condition::Fog => 0.4,
            Condition::Cloudy => 0.8,
            _ => 0.85,
        };
        self.cloud_cover.clamp(0.0, 1.0).max(floor)
    }

    /// How dark the clouds' undersides are, from 0 (white) to 1 (storm).
    pub fn gloom(&self) -> f32 {
        match self.condition {
            Condition::Clear | Condition::PartlyCloudy => 0.1,
            Condition::Cloudy | Condition::Fog => 0.35,
            Condition::Drizzle | Condition::Snow => 0.45,
            Condition::Rain => 0.6,
            Condition::Thunderstorm => 0.9,
        }
    }

    /// Whether the sun or moon can be seen through the clouds.
    pub fn sky_visible(&self) -> bool {
        self.cloudiness() < 0.7
    }
}
