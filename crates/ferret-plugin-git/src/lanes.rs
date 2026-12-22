//! Which lane each commit is drawn in, as Git Herder does it: a line of development keeps
//! its lane and color from its first commit to its last, and the branch in use goes
//! straight down the first lane.

use ferret_plugin_sdk::GraphRow;

struct Slot {
    waiting_for: String,
    color: u16,
    /// Kept for the branch in use, which has not appeared yet: nothing to draw.
    hidden: bool,
}

#[derive(Default)]
pub struct Lanes {
    slots: Vec<Option<Slot>>,
    next_color: u16,
}

impl Lanes {
    /// `head` gets the first lane.
    pub fn new(head: Option<&str>) -> Self {
        let mut lanes = Self::default();
        if let Some(head) = head {
            let color = lanes.new_color();
            lanes.slots.push(Some(Slot {
                waiting_for: head.to_owned(),
                color,
                hidden: true,
            }));
        }
        lanes
    }

    fn new_color(&mut self) -> u16 {
        self.next_color += 1;
        self.next_color - 1
    }

    fn put(&mut self, slot: Slot) -> usize {
        match self.slots.iter().position(Option::is_none) {
            Some(i) => {
                self.slots[i] = Some(slot);
                i
            }
            None => {
                self.slots.push(Some(slot));
                self.slots.len() - 1
            }
        }
    }

    /// Fills the lines of the next commit; children come before their parents.
    pub fn place(&mut self, id: &str, parents: &[&str], row: &mut GraphRow) {
        let waiting: Vec<usize> = (0..self.slots.len())
            .filter(|i| self.slots[*i].as_ref().is_some_and(|s| s.waiting_for == id))
            .collect();
        let lane = match waiting.first() {
            Some(lane) => *lane,
            None => {
                let color = self.new_color();
                self.put(Slot {
                    waiting_for: id.to_owned(),
                    color,
                    hidden: false,
                })
            }
        };
        let color = self.slots[lane].as_ref().map_or(0, |s| s.color);
        let line = |from: usize, to: usize, color: u16| [from as u16, to as u16, color];
        for (i, slot) in self.slots.iter().enumerate() {
            let Some(slot) = slot.as_ref().filter(|s| !s.hidden) else {
                continue;
            };
            if waiting.contains(&i) {
                row.top.push(line(i, lane, slot.color));
            } else if i != lane {
                row.top.push(line(i, i, slot.color));
            }
        }
        for i in waiting {
            self.slots[i] = None;
        }
        self.slots[lane] = parents.first().map(|first| {
            // Even when another lane waits for the same parent: both lines run to it.
            row.bottom.push(line(lane, lane, color));
            Slot {
                waiting_for: (*first).to_owned(),
                color,
                hidden: false,
            }
        });
        for parent in parents.iter().skip(1) {
            let same = |s: &Option<Slot>| {
                s.as_ref()
                    .is_some_and(|s| s.waiting_for == *parent && !s.hidden)
            };
            let target = match self.slots.iter().position(same) {
                Some(i) => i,
                None => {
                    let color = self.new_color();
                    self.put(Slot {
                        waiting_for: (*parent).to_owned(),
                        color,
                        hidden: false,
                    })
                }
            };
            let color = self.slots[target].as_ref().map_or(0, |s| s.color);
            row.bottom.push(line(lane, target, color));
        }
        // The other lines go on, also when a merge has just joined one of them.
        for [from, to, color] in row.top.clone() {
            if from == to && usize::from(from) != lane {
                row.bottom.push([from, to, color]);
            }
        }
        while matches!(self.slots.last(), Some(None)) {
            self.slots.pop();
        }
        (row.lane, row.color, row.hollow) = (lane as u16, color, parents.len() > 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(head: Option<&str>, commits: &[(&str, &[&str])]) -> Vec<GraphRow> {
        let mut lanes = Lanes::new(head);
        commits
            .iter()
            .map(|(id, parents)| {
                let mut row = GraphRow::default();
                lanes.place(id, parents, &mut row);
                row
            })
            .collect()
    }

    /// Every line that leaves a row arrives at the next one, and the other way round.
    fn joined(rows: &[GraphRow]) {
        for pair in rows.windows(2) {
            let ends = |lines: &[[u16; 3]], i: usize| {
                let mut out: Vec<[u16; 2]> = lines.iter().map(|l| [l[i], l[2]]).collect();
                out.sort_unstable();
                out.dedup();
                out
            };
            assert_eq!(ends(&pair[0].bottom, 1), ends(&pair[1].top, 0), "{pair:?}");
        }
    }

    #[test]
    fn a_branch_keeps_its_lane_until_it_is_merged() {
        let rows = draw(
            Some("m"),
            &[
                ("m", &["b", "f2"]),
                ("f2", &["f1"]),
                ("b", &["a"]),
                ("f1", &["a"]),
                ("a", &[]),
            ],
        );
        joined(&rows);
        assert_eq!(
            rows.iter().map(|r| r.lane).collect::<Vec<_>>(),
            [0, 1, 0, 1, 0]
        );
        assert!(rows[0].hollow && !rows[1].hollow);
        assert_eq!(rows[1].color, rows[3].color);
        // Both lines end at the commit where the branch began, and nothing goes on.
        assert_eq!(rows[4].top.len(), 2);
        assert!(rows[4].bottom.is_empty());
    }

    #[test]
    fn the_branch_in_use_has_the_first_lane() {
        // A newer branch comes first in the history.
        let rows = draw(
            Some("h"),
            &[("x", &["a"]), ("h", &["a"]), ("t", &["a"]), ("a", &[])],
        );
        joined(&rows);
        assert_eq!(
            rows.iter().map(|r| r.lane).collect::<Vec<_>>(),
            [1, 0, 2, 0]
        );
        // Its lane is not drawn before its first commit.
        assert!(rows[0].top.is_empty());
        assert_eq!(rows[0].bottom, [[1, 1, 1]]);
    }

    #[test]
    fn merges_of_many_and_histories_apart() {
        let rows = draw(
            None,
            &[
                ("o", &["a", "b", "c"]),
                ("c", &["r"]),
                ("b", &["r"]),
                ("a", &["r"]),
                ("r", &[]),
                ("z", &[]),
            ],
        );
        joined(&rows);
        assert_eq!(rows[5].lane, 0);
        assert!(rows[5].top.is_empty());
    }
}
