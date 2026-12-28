use std::collections::BTreeMap;
fn path(a: &[char], b: &[char]) -> Vec<(char, Option<char>, Option<char>)> {
    let w = b.len() + 1;
    let mut d = vec![0usize; (a.len() + 1) * w];
    for i in 0..=a.len() {
        d[i * w] = i
    }
    for j in 0..=b.len() {
        d[j] = j
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            d[i * w + j] = (d[(i - 1) * w + j] + 1)
                .min(d[i * w + j - 1] + 1)
                .min(d[(i - 1) * w + j - 1] + usize::from(a[i - 1] != b[j - 1]))
        }
    }
    let (mut i, mut j) = (a.len(), b.len());
    let mut r = vec![];
    while i > 0 || j > 0 {
        if i > 0
            && j > 0
            && d[i * w + j] == d[(i - 1) * w + j - 1] + usize::from(a[i - 1] != b[j - 1])
        {
            if a[i - 1] != b[j - 1] {
                r.push(('S', Some(a[i - 1]), Some(b[j - 1])))
            }
            i -= 1;
            j -= 1
        } else if i > 0 && d[i * w + j] == d[(i - 1) * w + j] + 1 {
            r.push(('D', Some(a[i - 1]), None));
            i -= 1
        } else {
            assert!(j > 0);
            r.push(('I', None, Some(b[j - 1])));
            j -= 1
        }
    }
    r.reverse();
    r
}
fn main() {
    for p in std::env::args().skip(1) {
        let raw = std::fs::read_to_string(&p).unwrap();
        let (mut chars, mut exact, mut edits) = (0, 0, 0);
        let mut kinds = BTreeMap::new();
        let mut pairs = BTreeMap::new();
        for l in raw.lines() {
            let Some((truth, pred)) = l.split_once('\t') else {
                continue;
            };
            let a: Vec<_> = truth.chars().collect();
            let b: Vec<_> = pred.chars().collect();
            chars += a.len();
            let e = path(&a, &b);
            exact += usize::from(e.is_empty());
            edits += e.len();
            for (k, x, y) in e {
                *kinds.entry(k).or_insert(0) += 1;
                *pairs.entry((k, x, y)).or_insert(0) += 1;
            }
        }
        let mut top: Vec<_> = pairs.into_iter().collect();
        top.sort_by_key(|(k, n)| (std::cmp::Reverse(*n), *k));
        println!(
            "{p} chars={chars} exact={exact} edits={edits} kinds={kinds:?} top={:?}",
            &top[..top.len().min(10)]
        );
    }
}
