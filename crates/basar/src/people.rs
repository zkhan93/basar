//! People: the registered ones, and which of them a face is (AD-16).
//!
//! Pure — fingerprints in, names out — so it is tested without a camera;
//! `basar-people` is the dora side, `tools/people.py enrol` writes the files.
//!
//! **Registered.** `people/<name>.json` holds a person's name and a few of
//! their face fingerprints (the faces node's `fingerprint` vectors, SFace),
//! taken at enrolment from where the camera will see them — head-on and
//! side-on look different to SFace, so both are worth having.
//!
//! **Matching.** A face is the registered person whose nearest fingerprint
//! is most similar (cosine), if that is at least `threshold`; SFace's own
//! published threshold is 0.363, and ours is stricter because a wrong
//! "yes" lets someone else's gestures through, while a wrong "no" only
//! makes you repeat yourself.
//!
//! **Per track.** A face track's answer is held: one fingerprint that
//! scores low (a turned head, a blink) does not unname a face already
//! named. It changes only when a fingerprint names someone else, or names
//! someone where there was no one.

use std::collections::HashMap;

use serde_json::Value;

/// Default match threshold, cosine similarity (SFace's own is 0.363).
pub const THRESHOLD: f64 = 0.45;

#[derive(Debug, Clone)]
pub struct Person {
    pub name: String,
    pub vectors: Vec<Vec<f64>>,
}

impl Person {
    /// From `people/<name>.json`.
    pub fn from_json(text: &str) -> Result<Person, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))?;
        let name = v["name"].as_str().ok_or("no `name`")?.to_string();
        let vectors: Vec<Vec<f64>> = v["vectors"]
            .as_array()
            .ok_or("no `vectors`")?
            .iter()
            .map(|x| {
                x.as_array()
                    .map(|a| a.iter().filter_map(Value::as_f64).collect::<Vec<f64>>())
                    .filter(|a| !a.is_empty())
                    .ok_or("a vector is not a list of numbers")
            })
            .collect::<Result<_, _>>()?;
        if vectors.is_empty() {
            return Err("no fingerprints".into());
        }
        Ok(Person { name, vectors })
    }
}

pub fn cosine(a: &[f64], b: &[f64]) -> f64 {
    if a.len() != b.len() {
        return 0.0;
    }
    let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na = a.iter().map(|x| x * x).sum::<f64>().sqrt();
    let nb = b.iter().map(|x| x * x).sum::<f64>().sqrt();
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na * nb)
    }
}

/// The registered people.
#[derive(Debug, Clone, Default)]
pub struct Registry {
    pub people: Vec<Person>,
    pub threshold: f64,
}

impl Registry {
    /// Who this fingerprint is, and how similar: the best person if at least
    /// the threshold, else `None` with the best similarity seen.
    pub fn identify(&self, vector: &[f64]) -> (Option<&Person>, f64) {
        let best = self
            .people
            .iter()
            .map(|p| {
                let s = p
                    .vectors
                    .iter()
                    .map(|v| cosine(v, vector))
                    .fold(f64::MIN, f64::max);
                (p, s)
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        match best {
            Some((p, s)) if s >= self.threshold => (Some(p), s),
            Some((_, s)) => (None, s),
            None => (None, 0.0),
        }
    }
}

/// Each face track's held answer.
#[derive(Debug, Default)]
pub struct Faces {
    known: HashMap<u64, Option<String>>,
}

impl Faces {
    /// A fingerprint for `track`: the answer to publish, if it is new — the
    /// track's first, or a change to a name.
    pub fn fingerprint(
        &mut self,
        registry: &Registry,
        track: u64,
        vector: &[f64],
    ) -> Option<(Option<String>, f64)> {
        let (who, similarity) = registry.identify(vector);
        let who = who.map(|p| p.name.clone());
        match self.known.get(&track) {
            // A name is held through a doubtful fingerprint.
            Some(Some(_)) if who.is_none() => None,
            Some(held) if *held == who => None,
            _ => {
                self.known.insert(track, who.clone());
                Some((who, similarity))
            }
        }
    }

    pub fn gone(&mut self, track: u64) {
        self.known.remove(&track);
    }

    /// Forget every answer: the registry changed, so each face is asked
    /// again at its next fingerprint.
    pub fn clear(&mut self) {
        self.known.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(i: usize, j: usize, mix: f64) -> Vec<f64> {
        let mut v = vec![0.0; 8];
        v[i] = 1.0 - mix;
        v[j] += mix;
        v
    }

    fn registry() -> Registry {
        Registry {
            people: vec![
                Person {
                    name: "zeeshan".into(),
                    vectors: vec![unit(0, 1, 0.0), unit(0, 2, 0.3)],
                },
                Person {
                    name: "guest".into(),
                    vectors: vec![unit(5, 6, 0.0)],
                },
            ],
            threshold: THRESHOLD,
        }
    }

    #[test]
    fn the_nearest_person_above_the_threshold_is_named() {
        let r = registry();
        assert_eq!(r.identify(&unit(0, 3, 0.2)).0.unwrap().name, "zeeshan");
        assert_eq!(r.identify(&unit(5, 3, 0.1)).0.unwrap().name, "guest");
        let (who, s) = r.identify(&unit(3, 4, 0.0));
        assert!(who.is_none() && s < THRESHOLD, "a stranger");
    }

    #[test]
    fn a_name_is_held_through_a_doubtful_fingerprint_but_changes_for_another_name() {
        let (r, mut f) = (registry(), Faces::default());
        assert_eq!(f.fingerprint(&r, 1, &unit(3, 4, 0.0)).unwrap().0, None);
        assert_eq!(f.fingerprint(&r, 1, &unit(3, 4, 0.0)), None, "unchanged");
        assert_eq!(
            f.fingerprint(&r, 1, &unit(0, 1, 0.0)).unwrap().0.as_deref(),
            Some("zeeshan"),
            "a stranger can become someone"
        );
        assert_eq!(f.fingerprint(&r, 1, &unit(3, 4, 0.0)), None, "held");
        assert_eq!(
            f.fingerprint(&r, 1, &unit(5, 6, 0.0)).unwrap().0.as_deref(),
            Some("guest")
        );
        f.gone(1);
        assert_eq!(f.fingerprint(&r, 1, &unit(3, 4, 0.0)).unwrap().0, None);
    }

    #[test]
    fn a_person_file_loads_and_a_broken_one_says_why() {
        let p = Person::from_json(r#"{"name":"z","vectors":[[1,0],[0,1]]}"#).unwrap();
        assert_eq!((p.name.as_str(), p.vectors.len()), ("z", 2));
        assert!(Person::from_json(r#"{"name":"z","vectors":[]}"#).is_err());
        assert!(Person::from_json(r#"{"vectors":[[1]]}"#).is_err());
    }
}
