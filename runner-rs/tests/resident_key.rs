mod common;

use pale_blue_dot_rs::catalog::slice_at;
use pale_blue_dot_rs::jobs::prepare_job;
use pale_blue_dot_rs::kernels;
use pale_blue_dot_rs::resident::{lung_resident_key, PipelineCache, ResidentCache};
use serde_json::json;

#[test]
fn pipeline_and_resident_caches_evict_without_leaking() {
    let mut pipelines = PipelineCache::new();
    pipelines.set("epilepsy-line-length", "hash-a", "pipe-a");
    assert_eq!(pipelines.get("epilepsy-line-length", "hash-a"), Some(&"pipe-a"));
    assert_eq!(pipelines.get("epilepsy-line-length", "hash-b"), None);
    pipelines.set("lung-cancer-docking", "hash-c", "pipe-b");
    assert_eq!(pipelines.size(), 2);
    pipelines.clear();
    assert_eq!(pipelines.size(), 0);

    let mut cache = ResidentCache::new(100);
    cache.remember("eeg-a", 1, 40);
    cache.remember("eeg-b", 2, 40);
    assert_eq!(cache.get("eeg-a").unwrap().buffer, 1);
    cache.remember("eeg-c", 3, 40);
    assert!(cache.get("eeg-b").is_none());
    assert_eq!(cache.stats().0, 2);
    cache.clear();
    assert_eq!(cache.stats().0, 0);
}

#[test]
fn two_batch_lung_cancer_resident_keys_do_not_reuse_prior_ligands() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    let first_unit = json!({
        "unitId": "wu-lung-a",
        "researchCause": "lung-cancer",
        "slice": slice_at("lung-cancer", 0).unwrap()
    });
    let second_unit = json!({
        "unitId": "wu-lung-b",
        "researchCause": "lung-cancer",
        "slice": slice_at("lung-cancer", 1).unwrap()
    });
    let first = prepare_job("lung-cancer", &first_unit, dir.path()).unwrap();
    let second = prepare_job("lung-cancer", &second_unit, dir.path()).unwrap();
    assert_eq!(first.resident_key, lung_resident_key(&first.input));
    assert_eq!(second.resident_key, lung_resident_key(&second.input));
    assert_eq!(first.resident_key.len(), 64);
    assert_ne!(
        first.resident_key,
        format!("lung-pocket-{}", first.prepared["pdbSha"].as_str().unwrap_or(""))
    );

    // Offline fixtures reuse erlotinib for every ligand, so mutate batch 2 the
    // same way the Node regression does: a later batch must not keep batch 1's key.
    let mut mutated = second.input.clone();
    let table = second.params[3] as usize;
    let ligand_offset = mutated[table] as usize;
    mutated[ligand_offset] += 2500;
    let mutated_key = lung_resident_key(&mutated);
    assert_ne!(mutated_key, first.resident_key);
    assert_ne!(mutated_key, second.resident_key);

    let mut cache = ResidentCache::new(8 * 1024 * 1024);
    let mut uploads = Vec::new();
    for (key, bytes) in [(&first.resident_key, first.input.len() * 4), (&mutated_key, mutated.len() * 4)] {
        if cache.get(key).is_none() {
            uploads.push(key.clone());
            cache.remember(key, key.clone(), bytes);
        }
    }
    assert_eq!(uploads, vec![first.resident_key.clone(), mutated_key.clone()]);

    let fresh = kernels::lung_kernel(&mutated, &second.params);
    let stale = kernels::lung_kernel(&first.input, &second.params);
    assert_ne!(fresh, stale);
}
