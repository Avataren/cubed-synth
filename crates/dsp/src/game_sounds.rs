//! Finished game sounds: patches for the synth engine, with what a game needs to
//! know to play them. Vehicles, weapons, struck things by material, footsteps,
//! weather, creatures, signals, interface sounds and magic.
//!
//! ```
//! # #[cfg(feature = "native-host")] {
//! use cubed_dsp::audio_engine::native::AudioEngine;
//! use cubed_dsp::game_sounds;
//!
//! let sound = game_sounds::find("impact_wood").unwrap();
//! let mut engine = AudioEngine::new_empty(48_000.0, 1, 128);
//! let voices = engine.init_with_patch(sound.patch).unwrap();
//! assert!(voices >= 1 && !sound.held);
//! # }
//! ```
//!
//! The velocity of the note is how hard it is struck: it changes the tone as well as
//! the level. Two hits are not alike where they are not in nature. A one-shot plays to
//! its end however short its note is; a held sound goes on until the note is let go,
//! never twice the same, and takes its time to stop where the real thing does.
//! The plasma cannon and `arcane_charge` charge while they are held and fire when they are let go.
//!
//! The patches are written by `examples/game_sounds`; change them there.

/// One sound. The macros go from 0 to 1 and are what a game turns while it plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GameSound {
    pub name: &'static str,
    pub title: &'static str,
    pub group: &'static str,
    /// What each of the four macros does; empty for one that does nothing.
    pub macros: [&'static str; 4],
    /// The MIDI note to play: others work, and move the pitch of what has one.
    pub note: u8,
    /// Whether it sounds as long as its note is held.
    pub held: bool,
    /// Its voice is free again after this many seconds at the latest: a one-shot's
    /// from its note's start, a held sound's from its note's end. Most is over long
    /// before, and an echo of it may ring on.
    pub seconds: f32,
    /// The patch, as JSON.
    pub patch: &'static str,
}

const HELD: bool = true;
const ONE_SHOT: bool = false;

macro_rules! sounds {
    ($($group:literal { $($name:literal, $title:literal, $note:literal, $held:ident,
        $seconds:literal, $macros:expr;)* })*) => {
        &[$($(GameSound {
            name: $name,
            title: $title,
            group: $group,
            macros: $macros,
            note: $note,
            held: $held,
            seconds: $seconds,
            patch: include_str!(concat!("../game_sounds/", $name, ".json")),
        },)*)*]
    };
}

/// Every sound, by group.
pub const GAME_SOUNDS: &[GameSound] = sounds! {
    "vehicles" {
        "v8_muscle", "V8 muscle car", 60, HELD, 1.0, ["Revs", "Load", "Muffling", "Overrun pops"];
        "motorbike_vtwin", "V-twin motorbike", 60, HELD, 1.0, ["Revs", "Load", "Muffling", "Overrun pops"];
        "diesel_truck", "Diesel truck", 60, HELD, 2.0, ["Revs", "Load", "Muffling", "Turbo whistle"];
        "electric_car", "Electric car", 60, HELD, 0.5, ["Speed", "Load", "Tyres and wind", ""];
        "chainsaw", "Chainsaw", 60, HELD, 1.0, ["Revs", "Bite", "Chips", ""];
        "propeller_plane", "Propeller plane", 60, HELD, 2.7, ["Revs", "Load", "Distance", ""];
        "helicopter", "Helicopter", 60, HELD, 3.5, ["Rotor speed", "Blade slap", "Distance", ""];
        "jet_turbine", "Jet engine", 60, HELD, 3.5, ["Throttle", "Afterburner", "Front to rear", "Distance"];
        "rocket", "Rocket engine", 60, HELD, 2.2, ["Thrust", "Crackle", "Distance", ""];
    }
    "weapons" {
        "explosion", "Explosion", 60, ONE_SHOT, 28.0, ["Distance", "Size", "Debris", ""];
        "artillery", "Distant artillery", 60, HELD, 12.0, ["Intensity", "Distance", "", ""];
        "gunshot", "Gunshot", 60, ONE_SHOT, 4.5, ["Distance", "Calibre", "", ""];
        "machine_gun", "Machine gun", 60, HELD, 1.0, ["Rate of fire", "Distance", "", ""];
        "laser", "Laser", 60, ONE_SHOT, 1.0, ["Pitch", "Length", "Grit", ""];
        "plasma_cannon", "Plasma cannon", 48, HELD, 1.5, ["Charge pitch", "Instability", "", ""];
        "sword_swing", "Sword swing", 60, ONE_SHOT, 1.0, ["Whistle", "Weight", "", ""];
        "sword_clash", "Sword on sword", 74, ONE_SHOT, 9.0, ["Weight", "Scrape", "Ring", ""];
    }
    "impacts" {
        "impact_wood", "Wooden crate", 45, ONE_SHOT, 2.0, ["Size", "Splinter", "Hollow", ""];
        "impact_metal", "Metal plate", 57, ONE_SHOT, 7.5, ["Size", "Damping", "Rattle", ""];
        "impact_stone", "Stone on stone", 76, ONE_SHOT, 2.5, ["Size", "Crumble", "", ""];
        "impact_ceramic", "Ceramic pot", 74, ONE_SHOT, 2.5, ["Size", "Break", "", ""];
        "impact_plastic", "Plastic box", 57, ONE_SHOT, 1.8, ["Size", "Hollow", "Rattle", ""];
        "glass_break", "Glass breaking", 84, ONE_SHOT, 5.5, ["Size", "Shards", "", ""];
        "body_thud", "Body falling", 38, ONE_SHOT, 2.5, ["Weight", "Armour", "", ""];
    }
    "footsteps" {
        "footstep_gravel", "Footstep on gravel", 60, ONE_SHOT, 1.8, ["Weight", "Scuff", "", ""];
        "footstep_wood", "Footstep on wood", 43, ONE_SHOT, 1.0, ["Weight", "Hollow", "", ""];
        "footstep_stone", "Footstep on stone", 60, ONE_SHOT, 2.2, ["Weight", "Heel", "Wet", ""];
        "footstep_snow", "Footstep in snow", 60, ONE_SHOT, 2.4, ["Weight", "Frost", "", ""];
        "footstep_water", "Footstep in water", 60, ONE_SHOT, 2.0, ["Depth", "Splash", "", ""];
    }
    "nature" {
        "campfire", "Campfire", 60, HELD, 1.0, ["Size", "Crackle", "Wet wood", ""];
        "rain", "Rain", 60, HELD, 1.5, ["Intensity", "Tin roof", "Drops nearby", ""];
        "thunder", "Thunder", 60, ONE_SHOT, 40.0, ["Distance", "Length", "", ""];
        "wind", "Wind", 60, HELD, 2.0, ["Strength", "Howl", "Gusts", ""];
        "sea", "Sea", 60, HELD, 2.5, ["Swell", "Distance", "", ""];
        "brook", "Brook", 60, HELD, 1.5, ["Flow", "Size", "", ""];
    }
    "creatures" {
        "wolf_howl", "Wolf howls", 66, ONE_SHOT, 9.0, ["Size", "Mournful to eager", "Distance", ""];
        "dog_bark", "Dog barks", 62, ONE_SHOT, 1.5, ["Size", "Anger", "", ""];
        "lion_roar", "Lion roars", 40, ONE_SHOT, 5.0, ["Size", "Rage", "Distance", ""];
        "bear_growl", "Bear growls", 36, HELD, 2.0, ["Size", "Rage", "", ""];
        "horse_neigh", "Horse neighs", 76, ONE_SHOT, 5.5, ["Size", "Fear", "", ""];
        "frog_croak", "Frog croaks", 50, ONE_SHOT, 2.0, ["Size", "Wetness", "", ""];
        "snake_hiss", "Snake hisses", 60, HELD, 1.0, ["Size", "Anger", "", ""];
        "rat_squeak", "Rat squeaks", 98, ONE_SHOT, 2.0, ["Size", "Fear", "", ""];
        "whale_song", "Whale sings", 47, ONE_SHOT, 13.0, ["Size", "Sorrow to joy", "Distance", ""];
        "crow_caw", "Crow caws", 62, ONE_SHOT, 3.0, ["Size", "Hoarseness", "Distance", ""];
        "songbird", "Songbird sings", 95, HELD, 1.0, ["Size", "Calm to lively", "Distance", ""];
        "owl_hoot", "Owl hoots", 62, ONE_SHOT, 5.0, ["Size", "Tremble", "Distance", ""];
        "seagulls", "Seagulls cry", 82, HELD, 1.5, ["Size", "Quarrel", "Distance", ""];
        "ogre_grunt", "Ogre grunts", 37, ONE_SHOT, 1.8, ["Size", "Effort", "Pain", ""];
        "goblin_chatter", "Goblin chatters", 58, HELD, 1.0, ["Size", "Mood", "Malice", ""];
        "zombie_moan", "Zombie moans", 42, ONE_SHOT, 7.0, ["Size", "Rot", "Hunger", ""];
        "dragon_roar", "Dragon roars", 34, ONE_SHOT, 7.5, ["Size", "Rage", "Fire", ""];
        "giant_asleep", "Giant asleep", 36, HELD, 5.0, ["Size", "Depth of sleep", "", ""];
        "crowd_murmur", "Crowd murmurs", 47, HELD, 3.0, ["Calm to uproar", "Distance", "", ""];
        "creature_baby", "Baby creature", 70, ONE_SHOT, 5.0, ["Sad to happy", "Size", "", ""];
    }
    "signals" {
        "siren", "Motor siren", 60, HELD, 4.8, ["Speed", "Distance", "", ""];
        "sonar", "Sonar ping", 86, ONE_SHOT, 6.0, ["Range of the echo", "Echo", "", ""];
        "car_horn", "Car horn", 65, HELD, 0.5, ["Muffling", "", "", ""];
        "ship_horn", "Ship horn", 36, HELD, 1.0, ["Distance", "", "", ""];
    }
    "interface" {
        "coin", "Coin", 83, ONE_SHOT, 2.0, ["Pitch", "Sparkle", "", ""];
        "menu_click", "Menu click", 84, ONE_SHOT, 0.5, ["Pitch", "", "", ""];
        "menu_confirm", "Menu confirm", 76, ONE_SHOT, 1.0, ["Pitch", "", "", ""];
        "power_up", "Power-up", 60, ONE_SHOT, 3.2, ["Pitch", "Sparkle", "", ""];
        "fail", "Fail", 60, ONE_SHOT, 1.2, ["Pitch", "", "", ""];
    }
    "magic" {
        "force_field", "Force field", 45, HELD, 1.0, ["Strain", "Pitch", "", ""];
        "portal", "Portal", 36, HELD, 1.5, ["Opening", "Instability", "", ""];
        "magic_spell", "Magic spell", 72, ONE_SHOT, 6.5, ["Power", "Dark to light", "", ""];
        "electric_arc", "Electric arc", 60, HELD, 1.0, ["Power", "Flicker", "", ""];
        "fireball", "Fireball", 60, ONE_SHOT, 4.0, ["Size", "Crackle", "", ""];
        "fire_burst", "Fire burst", 60, ONE_SHOT, 10.0, ["Size", "Embers", "", ""];
        "fire_breath", "Fire breath", 60, HELD, 1.5, ["Power", "Dragon", "Crackle", ""];
        "ice_spear", "Ice spear", 60, ONE_SHOT, 7.5, ["Size", "Crackle", "", ""];
        "frost_nova", "Frost nova", 60, ONE_SHOT, 8.0, ["Size", "Crackle", "", ""];
        "ice_shatter", "Ice shatters", 60, ONE_SHOT, 4.0, ["Size", "Bits", "", ""];
        "lightning_strike", "Lightning strike", 60, ONE_SHOT, 6.0, ["Power", "Sparks", "", ""];
        "chain_lightning", "Chain lightning", 60, ONE_SHOT, 4.0, ["Jumps", "Power", "", ""];
        "wind_blast", "Wind blast", 60, ONE_SHOT, 6.0, ["Force", "Leaves", "", ""];
        "stone_spikes", "Stone spikes", 60, ONE_SHOT, 6.0, ["Size", "Rubble", "", ""];
        "water_surge", "Water surge", 60, ONE_SHOT, 6.0, ["Size", "Spray", "", ""];
        "poison_cloud", "Poison cloud", 60, HELD, 2.0, ["Bubbling", "Acid", "Sickness", ""];
        "vines", "Grasping vines", 60, ONE_SHOT, 5.0, ["Thickness", "Leaves", "", ""];
        "arcane_missile", "Arcane missile", 74, ONE_SHOT, 2.0, ["Power", "Flight time", "Fizz", ""];
        "magic_beam", "Magic beam", 40, HELD, 2.0, ["Power", "Churn", "Sparks", ""];
        "arcane_charge", "Charge and release", 48, HELD, 4.0, ["Power", "Tension", "Sparkle", ""];
        "teleport", "Teleport", 57, ONE_SHOT, 3.0, ["Size", "Sparkle", "Length", ""];
        "levitate", "Levitation", 48, HELD, 6.0, ["Height", "Weight", "Wobble", ""];
        "slow_time", "Time slows", 60, ONE_SHOT, 11.0, ["Duration", "Depth", "Clock", ""];
        "dispel", "Dispel", 64, ONE_SHOT, 3.0, ["Size", "Dust", "", ""];
        "spell_fizzle", "Spell fizzles", 67, ONE_SHOT, 4.0, ["Pitch", "Sputter", "Sparks", ""];
        "heal", "Healing", 62, ONE_SHOT, 5.0, ["Power", "Sparkle", "", ""];
        "holy_smite", "Holy smite", 50, ONE_SHOT, 5.0, ["Power", "Radiance", "Distance", ""];
        "blessing", "Blessing", 62, ONE_SHOT, 7.0, ["Power", "Bells", "", ""];
        "resurrection", "Resurrection", 50, ONE_SHOT, 7.0, ["Power", "Sparkle", "Heartbeat", ""];
        "shield_raise", "Shield raised", 57, ONE_SHOT, 7.0, ["Power", "Size", "Ring", ""];
        "shield_hit", "Shield struck", 57, ONE_SHOT, 5.0, ["Wear", "Size", "", ""];
        "shield_break", "Shield breaks", 57, ONE_SHOT, 5.0, ["Shards", "Size", "", ""];
        "curse", "Curse", 45, ONE_SHOT, 6.0, ["Depth", "Whispers", "", ""];
        "shadow_bolt", "Shadow bolt", 45, ONE_SHOT, 6.0, ["Power", "Gather", "", ""];
        "life_drain", "Life drain", 45, HELD, 2.8, ["Heartbeat", "Thirst", "Moan", ""];
        "summon_demon", "Demon summoned", 33, ONE_SHOT, 10.0, ["Size", "Rage", "Rift", ""];
        "ghost_wail", "Ghost", 57, ONE_SHOT, 9.0, ["Pitch", "Torment", "", ""];
        "raise_dead", "Raising the dead", 60, ONE_SHOT, 10.0, ["Bones", "Size", "Breath", ""];
        "dark_ritual", "Dark ritual", 36, HELD, 1.5, ["Voices", "Whispers", "Scrapes", ""];
        "enchant", "Enchanting", 69, ONE_SHOT, 6.0, ["Power", "Burn", "Weight", ""];
        "rune_activate", "Rune activated", 38, ONE_SHOT, 6.0, ["Power", "Size", "Glow", ""];
        "magic_pickup", "Magic item", 81, ONE_SHOT, 5.0, ["Rarity", "Pitch", "", ""];
        "potion", "Potion", 53, ONE_SHOT, 4.0, ["Strength", "Foul to good", "Bottle size", ""];
        "level_up", "Level up", 62, ONE_SHOT, 7.0, ["Grandeur", "Light", "", ""];
        "secret_found", "Secret revealed", 69, ONE_SHOT, 7.0, ["Wonder", "Pitch", "", ""];
        "wand_flick", "Wand flick", 90, ONE_SHOT, 2.0, ["Power", "Embers to glass", "", ""];
    }
};

/// The sound called `name`.
pub fn find(name: &str) -> Option<&'static GameSound> {
    GAME_SOUNDS.iter().find(|sound| sound.name == name)
}
