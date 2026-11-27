use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::hash::{BuildHasherDefault, Hash, Hasher};

pub type StateVec = Vec<i32>;

#[derive(Default)]
pub struct FastHasher(u64);

impl Hasher for FastHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut h = self.0;
        for &b in bytes {
            h = h.rotate_left(5) ^ (b as u64);
            h = h.wrapping_mul(0x517c_c1b7_2722_0a95);
        }
        self.0 = h;
    }

    #[inline]
    fn write_i32(&mut self, i: i32) {
        self.0 = (self.0 ^ (i as u32 as u64)).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.0 = (self.0 ^ (i as u64)).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

pub type FastMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<FastHasher>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    Env,
    Prog,
}

pub enum Outcome<S> {
    State(S),
    Viol(&'static str),
    ViolOwned(String),
}

pub struct Step<S> {
    pub label: String,
    pub kind: StepKind,
    pub target: Outcome<S>,
}

pub struct ExploreResult<S> {
    pub states: usize,
    pub transitions: usize,
    pub viol: BTreeMap<String, (String, usize, String)>,
    pub bad: BTreeMap<String, (usize, usize)>,
    pub cycle: Option<usize>,
    pub cyc_class: Option<&'static str>,
    pub state_table: Vec<S>,
    pub parent: Vec<Option<(usize, String)>>,
}

pub fn explore<S, C, Tr, Sk, Cy, Tm>(
    init: S,
    cfg: &C,
    trace_mode: bool,
    mut tr: Tr,
    mut sinks: Sk,
    cyc_class: Option<Cy>,
    terminal: Option<Tm>,
) -> ExploreResult<S>
where
    S: Clone + Eq + Hash,
    Tr: FnMut(&S, &C) -> Vec<Step<S>>,
    Sk: FnMut(&S) -> Vec<&'static str>,
    Cy: Fn(&S) -> &'static str,
    Tm: Fn(&S) -> bool,
{
    let mut state_to_id: FastMap<S, usize> = FastMap::default();
    let mut state_table: Vec<S> = Vec::new();
    let mut parent: Vec<Option<(usize, String)>> = Vec::new();
    let mut q: VecDeque<usize> = VecDeque::new();
    let mut prog: Vec<Vec<usize>> = Vec::new();
    let mut viol: BTreeMap<String, (String, usize, String)> = BTreeMap::new();
    let mut nt: usize = 0;

    state_to_id.insert(init.clone(), 0);
    state_table.push(init);
    if trace_mode {
        parent.push(None);
    }
    prog.push(Vec::new());
    q.push_back(0);

    while let Some(sid) = q.pop_front() {
        let s = state_table[sid].clone();
        let steps = tr(&s, cfg);
        let mut pl: Vec<usize> = Vec::new();
        for step in steps {
            nt += 1;
            let t = match step.target {
                Outcome::Viol(msg) => {
                    let key = msg.split(' ').next().unwrap_or("").to_string();
                    viol.entry(key)
                        .or_insert_with(|| (msg.to_string(), sid, step.label));
                    continue;
                }
                Outcome::ViolOwned(msg) => {
                    let key = msg.split(' ').next().unwrap_or("").to_string();
                    viol.entry(key).or_insert((msg, sid, step.label));
                    continue;
                }
                Outcome::State(t) => t,
            };
            if let Some(ref term) = terminal
                && term(&s)
                && !term(&t)
            {
                viol.entry("I6".to_string()).or_insert_with(|| {
                    ("I6 끝 상태에서 나가는 전이".to_string(), sid, step.label.clone())
                });
            }
            let tid = if let Some(&existing) = state_to_id.get(&t) {
                existing
            } else {
                let id = state_table.len();
                state_to_id.insert(t.clone(), id);
                state_table.push(t);
                if trace_mode {
                    parent.push(Some((sid, step.label)));
                }
                prog.push(Vec::new());
                q.push_back(id);
                id
            };
            if step.kind == StepKind::Prog && tid != sid {
                pl.push(tid);
            }
        }
        prog[sid] = pl;
    }

    let mut bad: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for (sid, pl) in prog.iter().enumerate() {
        if pl.is_empty() {
            for name in sinks(&state_table[sid]) {
                let entry = bad.entry(name.to_string()).or_insert((0, sid));
                entry.0 += 1;
            }
        }
    }

    let mut cyc: Option<usize> = None;
    let mut color = vec![0u8; prog.len()];
    let mut stack: Vec<(usize, usize)> = Vec::new();
    'outer: for root in 0..prog.len() {
        if color[root] != 0 {
            continue;
        }
        color[root] = 1;
        stack.push((root, 0));
        while let Some((node, idx)) = stack.last_mut() {
            let n = *node;
            if *idx < prog[n].len() {
                let nx = prog[n][*idx];
                *idx += 1;
                let cc = color[nx];
                if cc == 0 {
                    color[nx] = 1;
                    stack.push((nx, 0));
                } else if cc == 1 {
                    cyc = Some(nx);
                    break 'outer;
                }
            } else {
                color[n] = 2;
                stack.pop();
            }
        }
    }

    let resolved_cyc_class = cyc.map(|cid| {
        if let Some(ref f) = cyc_class {
            f(&state_table[cid])
        } else {
            "C"
        }
    });

    ExploreResult {
        states: state_table.len(),
        transitions: nt,
        viol,
        bad,
        cycle: cyc,
        cyc_class: resolved_cyc_class,
        state_table,
        parent,
    }
}

pub fn trace(parent: &[Option<(usize, String)>], mut sid: usize) -> Vec<String> {
    let mut steps = Vec::new();
    if parent.is_empty() {
        return steps;
    }
    while let Some((p, ref lab)) = parent[sid] {
        steps.push(lab.clone());
        sid = p;
    }
    steps.reverse();
    steps
}

pub fn show_state(s: &[i32], names: &[&str]) -> String {
    names
        .iter()
        .zip(s.iter())
        .map(|(n, v)| format!("{n}={v}"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn found<S>(res: &ExploreResult<S>) -> Vec<String> {
    let mut set: BTreeSet<String> = BTreeSet::new();
    for k in res.viol.keys() {
        set.insert(k.clone());
    }
    for k in res.bad.keys() {
        set.insert(k.clone());
    }
    let mut names: Vec<String> = set.into_iter().collect();
    if let Some(cc) = res.cyc_class {
        names.push(format!("순환({cc})"));
    }
    names
}

pub fn report<S: AsRef<[i32]>>(
    name: &str,
    res: &ExploreResult<S>,
    names: &[&str],
    expect_clean: bool,
    props: Option<&[&str]>,
    detail: bool,
) -> bool {
    let got = found(res);
    let ok = got.is_empty();
    let pad = 44usize.saturating_sub(name.chars().count());
    let spaces = " ".repeat(pad);
    let summary = if ok {
        "반례 0".to_string()
    } else {
        format!("반례: {}", got.join(", "))
    };
    println!(
        "{name}{spaces} 상태 {:>8}  전이 {:>9}  {summary}",
        res.states, res.transitions
    );
    if let Some(props) = props {
        let mut cnt = Vec::with_capacity(props.len());
        for &p in props {
            let mut n = usize::from(res.viol.contains_key(p))
                + res.bad.get(p).map_or(0, |b| b.0);
            if res.cyc_class == Some(p) {
                n += 1;
            }
            cnt.push(format!("{p}={n}"));
        }
        println!(
            "    성질별 반례 수: {}  순환={}",
            cnt.join(" "),
            usize::from(res.cycle.is_some())
        );
    }
    if !ok && detail {
        if let Some((what, sid, lab)) = res.viol.values().next() {
            println!("    위반: {what}");
            let mut steps = trace(&res.parent, *sid);
            steps.push(lab.clone());
            for (i, st) in steps.iter().enumerate() {
                println!("      {:>2}. {st}", i + 1);
            }
        } else if let Some((k, &(_, sid))) = res.bad.iter().next() {
            println!("    {k} 위반: 진행 전이만으로는 더 나아가지 못하는 끝 상태");
            let steps = trace(&res.parent, sid);
            for (i, st) in steps.iter().enumerate() {
                println!("      {:>2}. {st}", i + 1);
            }
            println!("      끝 상태: {}", show_state(res.state_table[sid].as_ref(), names));
        } else if let Some(cid) = res.cycle {
            let cc = res.cyc_class.unwrap_or("C");
            println!(
                "    {cc} 위반: 진행 전이에 순환이 있다(목표에 닿지 못하고 돈다): {}",
                show_state(res.state_table[cid].as_ref(), names)
            );
        }
    }
    if ok != expect_clean {
        println!(
            "    !! 기대와 다름 (기대: {})",
            if expect_clean { "반례 0" } else { "반례 있음" }
        );
    }
    ok == expect_clean
}
