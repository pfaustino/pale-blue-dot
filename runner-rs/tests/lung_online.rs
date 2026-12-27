use pale_blue_dot_rs::jobs::ligand_fetch_plan;
use serde_json::json;

#[test]
fn online_lung_ligand_fetch_uses_pubchem_smiles_without_fixtures() {
    let chosen = json!({
        "molecule_chembl_id": "CHEMBL68920",
        "canonical_smiles": "Cc1cc(C)c(/C=C2\\C(=O)Nc3ncnc(Nc4ccc(F)c(Cl)c4)c32)[nH]1"
    });
    let plan = ligand_fetch_plan(&chosen, false);
    assert_eq!(plan.file_name, "CHEMBL68920.sdf");
    assert!(plan.url.contains("pubchem.ncbi.nlm.nih.gov"));
    assert!(plan.url.contains("smiles="));
    assert!(!plan.url.contains("erlotinib"));
    assert!(!plan.offline);
}

#[test]
fn offline_lung_ligand_fetch_keeps_erlotinib_fixture_name() {
    let chosen = json!({
        "molecule_chembl_id": "CHEMBL68920",
        "canonical_smiles": "CCO"
    });
    let plan = ligand_fetch_plan(&chosen, true);
    assert_eq!(plan.file_name, "erlotinib.sdf");
    assert!(plan.offline);
}
