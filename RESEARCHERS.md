# Pale Blue Dot Phase 0: shortlist of 10 target researchers

Compiled 25 Dec 2026 (PT). Every person below was checked against a live page, publication record, or repository during this research. Emails are listed only where they appear on the person's official lab, university, or project page.

## Ranked shortlist

### 1. Prof. Carolina Horta Andrade: LabMol, Faculty of Pharmacy, Federal University of Goiás (UFG), Brazil
- **Title/affiliation (verified):** Associate Professor and head of LabMol (Laboratory of Molecular Modeling and Drug Design). The LabMol team page lists her as "Coordenadora" / Lab Director.
- **Cause:** Neglected tropical diseases and emerging viruses: schistosomiasis, Zika, and coronaviruses.
- **Active workload and tooling:** She was PI of OpenZika on World Community Grid, which docked compounds against Zika targets. LabMol's 2026 papers include "Discovering Macrolide SmTGR Inhibitors via QSAR and Molecular Docking for Schistosomiasis Repurposing" (J. Braz. Chem. Soc., 2026, doi:10.21577/0103-5053.20260050) and "Structure- and Ligand-Based Discovery of Novel 3-Chymotrypsin-Like Protease Nonpeptidomimetic Hits" (ChemMedChem, published 9 Apr 2026, doi:10.1002/cmdc.202501083). The lab lists virtual screening, docking, QSAR, and molecular dynamics among its methods.
- **Why it fits:** She has already run a docking screen on volunteer computers and published the results, so she knows the model works. Docking splits one ligand, or a small batch of ligands, per unit, which fits the 10–60 minute window. Ligand libraries and protein structures are public, so there is no PHI. As a Brazilian public-university lab she is a good match for the non-monetary track.
- **Links:** https://www.labmol.com.br/ · team page with email: https://www.labmol.com.br/equipe · OpenZika researchers: https://worldcommunitygrid.org/research/zika/researchers.do · ORCID 0000-0003-3453-6592 · X @carolinahortago (as listed on the WCG page)
- **Public email:** carolina@ufg.br (on the LabMol team page)
- **Outreach angle:** "You already turned volunteer computing into published Zika inhibitors through OpenZika. We would like to run your next LabMol docking screen, for example the schistosomiasis SmTGR work, as a small, citable pilot on Pale Blue Dot, with every unit checked by independent recomputation."

### 2. Assoc. Prof. Marko Jukić: Dept. of Applied Natural Sciences, UP FAMNIT (University of Primorska), and Faculty of Chemistry and Chemical Engineering, University of Maribor, Slovenia
- **Title/affiliation (verified):** "doc. dr." (assistant/associate professor). The UP FAMNIT staff page lists him in the Department of Applied Natural Sciences. A November 2026 University of Primorska news item calls him assistant professor in one place and associate professor in another. ORCID lists University of Maribor, associate professor.
- **Cause:** Antiviral drug discovery, including SARS-CoV-2 and Ebola. Volunteers vote on which target comes next.
- **Active workload and tooling:** He co-founded SiDock@home, a CPU BOINC docking project that uses CmDock, his open-source fork of RxDock/rDock. The project posted a July 2026 update saying it had been restored after long maintenance. He is corresponding author of "SiDock@home: Citizen Science and Open Science for Computational Drug Discovery Against SARS-CoV-2" (PoS, CS4Health2025, published 30 Jun 2026). In November 2026 he received a Slovenian open-science award for this work.
- **Why it fits:** His workload is already packaged as BOINC CPU docking units, which is the closest match to the platform's BOINC-first plan. The data are public compound libraries and viral protein structures. He champions open and citizen science. The catch is that he runs his own volunteer project, so frame the pitch as extra capacity or a paid tier, not a replacement.
- **Links:** https://www.famnit.upr.si/employees/doc-dr-marko-jukic/ · https://www.sidock.si/sidock/ · CmDock: https://gitlab.com/Jukic/cmdock · paper: https://pos.sissa.it/524/031/ · award: https://www.upr.si/en/about-the-university/news-and-announcements/assist-prof-marko-jukic-phd-among-the-first-recipients-of-the-pusnik-awards
- **Public email:** marko.jukic@famnit.upr.si (on the FAMNIT staff page)
- **Outreach angle:** "Your CmDock screens are already split into BOINC work units, so a timed slice on Pale Blue Dot would take very little packaging. We would offer it as extra, independently verified capacity for the targets your volunteers vote for, on the non-monetary, citable track."

### 3. Dr. Miquel Duran-Frigola (with co-founder Gemma Turon): Ersilia Open Source Initiative, Barcelona (nonprofit foundation)
- **Title/affiliation (verified):** Co-founder and Science & Technology Director. Gemma Turon is co-founder and Executive Director. Both are listed on the Ersilia About page.
- **Cause:** Antimicrobial resistance and neglected infectious diseases such as malaria and tuberculosis, with a focus on the Global South.
- **Active workload and tooling:** The public repo ersilia-os/abaumannii-enamine-real-screening (created Jan 2025, last push Mar 2025) describes screening the Enamine REAL 1.7-billion-compound library against about 30 Acinetobacter baumannii activity models, to pick compounds for testing at H3D in Cape Town. The pipeline is scripted in Python and uses Naive Bayes and FLAML random-forest models, fingerprint calculations, and Ersilia Model Hub models. A separate repo, ersilia-os/pabb-docking, covers docking against the PabB enzyme.
- **Why it fits:** Scoring 1.7 billion molecules is embarrassingly parallel and can be batched into units of any length. The inputs are public libraries and public bioactivity data. As a charity working on neglected diseases, Ersilia is a natural fit for the non-monetary track, and its open-source culture suits a documented pipeline.
- **Links:** https://ersilia.io/about/ · https://github.com/ersilia-os/abaumannii-enamine-real-screening · https://github.com/ersilia-os/ersilia · GitHub @miquelduranfrigola
- **Public email:** none found on the Ersilia site pages I checked.
- **Outreach angle:** "Your Enamine REAL screens against A. baumannii models are exactly the kind of embarrassingly parallel job home computers handle well. We would run a bounded slice for free and give you a verified throughput and cost report you can cite."

### 4. Assoc. Prof. Fidele Ntie-Kang: University of Buea Center for Drug Discovery (UB-CeDD), Cameroon
- **Title/affiliation (verified):** Associate Professor of Pharmaceutical Sciences/Chemistry and head of UB-CeDD, per the UB-CeDD team page and his Gates Grand Challenges profile.
- **Cause:** Drugs from African medicinal plants for neglected diseases, malaria, viral infections, and cancer.
- **Active workload and tooling:** He co-maintains the African Natural Products Database (ANPDB), which holds more than 11,400 compounds. His 2025–2026 computational papers include "Disruption of Marburg virus VP35–dsRNA interactions by natural compounds" (Scientific African, 2026), the preprint "Novel chemical scaffolds for influenza A M2 ion channel blockers beyond adamantanes" (Oct 2026), "Binding affinity and structural dynamics of amygdalin-HER2 interactions" (LabMed Discovery, 2025), and "In silico identification of potential COX-2 inhibitors from sapelenins" (2026). These use docking and molecular dynamics.
- **Why it fits:** He has publicly described infrastructure limits, including power cuts that led the lab to install solar panels. That makes free compute valuable to him. Docking a natural-product library against several targets splits cleanly into small units, and the data are public. He is a strong candidate for the non-monetary track.
- **Links:** https://www.ub-cedd.org/team · https://gcgh.grandchallenges.org/champion/fidele-ntie-kang · ANPDB: https://phabidb.vm.uni-freiburg.de/anpdb/ · interview: https://www.gavi.org/vaccineswork/ai-sifts-africas-natural-remedies-drug-discovery
- **Public email:** fidele.ntie-kang@ubuea.cm (on the UB-CeDD team page and the ANPDB page)
- **Outreach angle:** "ANPDB holds more than 11,000 African natural products that could be docked against malaria, viral, and cancer targets. We would run that screen on donated home computers at no cost to UB-CeDD and return verified results with a provenance record."

### 5. Prof. Stefano Forli: Department of Integrative Structural and Computational Biology, Scripps Research
- **Title/affiliation (verified):** Professor, and Director of the National Resource for Structure-based Computational Drug Discovery and Design (RSD3), per his Scripps faculty page.
- **Cause:** Structure-based drug discovery, including antivirals. He led OpenPandemics – COVID-19 on World Community Grid.
- **Active workload and tooling:** His lab develops and distributes AutoDock, AutoDock Vina, AutoDock-GPU, and Meeko (J. Chem. Inf. Model., 2025). The forlilab GitHub repositories for Vina were updated in December 2026. The lab site says it led OpenPandemics with IBM and WCG to screen millions of drug candidates. WCG now lists OpenPandemics as completed.
- **Why it fits:** He has run citizen-science docking before, and Vina is CPU-based, scriptable, and easy to split one ligand per unit. His lab is well resourced, though, with ORNL, TACC, NVIDIA, and IBM partnerships, so he is less likely to need the compute. His value is as a credible reference customer and as the source of the docking tools.
- **Links:** https://www.scripps.edu/faculty/forli/ · https://forlilab.org/ · https://github.com/forlilab/AutoDock-Vina · https://github.com/forlilab
- **Public email:** none found on the pages I checked.
- **Outreach angle:** "OpenPandemics showed that home computers can screen millions of candidates with AutoDock. With that project now completed on WCG, would you consider a small Pale Blue Dot pilot that reruns a Vina screen with per-unit provenance and independent recompute?"

### 6. Assoc. Prof. David Ryan Koes: Dept. of Computational and Systems Biology, University of Pittsburgh
- **Title/affiliation (verified):** Associate Professor and Vice Chair, Education, per the Pitt CSB faculty page. His lab page says the same.
- **Cause:** Open-source tools for drug discovery, applied to finding new therapeutics.
- **Active workload and tooling:** He leads gnina, an open-source deep-learning docking program. The paper is "GNINA 1.3: the next increment in molecular docking with deep learning" (J. Cheminform., 2 Mar 2025). The gnina GitHub repo was updated on 8 Dec 2026. His lab motto is "Removing barriers to computational drug discovery one bit at a time."
- **Why it fits:** gnina is containerizable, and each ligand docks independently, so units are easy to bound and recompute. It can run on CPU, though it is faster on GPU, so the timed slice would show whether home CPUs are fast enough. He is committed to open source, which suits a documented, no-lock-in pilot. He is more a tools partner than a compute-starved lab.
- **Links:** https://bits.csb.pitt.edu/ · https://www.csb.pitt.edu/leadership/david-koes/ · https://github.com/gnina/gnina · PMC: https://pmc.ncbi.nlm.nih.gov/articles/PMC11874439/
- **Public email:** dkoes@pitt.edu (on the Pitt CSB faculty page)
- **Outreach angle:** "gnina already lowers the barrier to docking. We would like to benchmark a bounded gnina screen on ordinary home CPUs and GPUs as a citable pilot, and publish the throughput and verification results openly."

### 7. Prof. Nick van de Giesen: Water Resources Management, TU Delft, Netherlands
- **Title/affiliation (verified):** Professor, per the TU Delft staff page, which lists 2026 publications.
- **Cause:** Better rainfall forecasts for smallholder farmers in sub-Saharan Africa as the climate changes.
- **Active workload and tooling:** He leads the Africa Rainfall Project on World Community Grid, which runs the Weather Research and Forecasting (WRF) model at 1 km resolution over Africa. The July 2025 project update said the simulations were about two-thirds complete and expected to finish within 12 months.
- **Why it fits:** He already relies on volunteer computing, and the cause appeals to the public. The main risk is unit size: WRF runs can be long and memory-heavy. CPDN's current WRF tasks, for comparison, run about 10 days or more and need 6 GB of memory. A pilot would need a deliberately small domain or short simulated period to fit the 10–60 minute window. Treat this as a climate entry that needs a scoping call first.
- **Links:** https://www.tudelft.nl/en/staff/n.c.vandegiesen/ · https://www.worldcommunitygrid.org/research/arp1/overview.do · update: https://www.worldcommunitygrid.org/about_us/article.s?articleId=824
- **Public email:** N.C.vandeGiesen@tudelft.nl (on the TU Delft staff page)
- **Outreach angle:** "The Africa Rainfall Project showed that volunteers will run weather simulations for African farmers. If a follow-on ensemble, such as more seasons or parameter variants, can be cut into short units, we would run a timed slice and report the throughput."

### 8. Prof. A. Park Williams: Scripps Institution of Oceanography, UC San Diego (HyFiVeS Research Group)
- **Title/affiliation (verified):** Professor, Scripps Institution of Oceanography, UCSD, per the group People page.
- **Cause:** Wildfire, drought, and climate risk in the western United States.
- **Active workload and tooling:** He is lead author of "The Western United States Large Forest-Fire Stochastic Simulator (WULFFSS) 1.0" (Geosci. Model Dev., 4 Feb 2026). WULFFSS is a stochastic monthly gridded fire model "designed to run within a vegetation ecosystem model," built for efficient ensemble generation from public climate and fire data.
- **Why it fits:** Stochastic ensembles are embarrassingly parallel, and each realization or parameter set can be one unit. The data are public. Because the model is statistical, units are likely light on CPU and memory. One caveat: I could not confirm that the code is public or how long one realization takes, so the timed slice matters here.
- **Links:** https://www.aparkwilliams.com/ · https://www.aparkwilliams.com/people · https://gmd.copernicus.org/articles/19/1157/2026/
- **Public email:** p9williams [at] ucsd [dot] edu (obfuscated on the group People page)
- **Outreach angle:** "WULFFSS is built for large ensembles of western-US fire futures. We could run a big ensemble across donated home computers as a free, citable pilot, with each realization checked by recomputation."

### 9. Dr. Josef Ďurech: Astronomical Institute, Charles University, Prague
- **Title/affiliation (verified):** doc. (associate professor) and deputy director, per the Charles University directory. His ORCID lists 2025 papers.
- **Cause:** Mapping asteroid shapes and spins, which feeds into understanding the solar system's history and asteroid impact risk through the Yarkovsky effect.
- **Active workload and tooling:** He directs Asteroids@home, an active BOINC project for asteroid light-curve inversion. The project site explains that the search over rotation periods "can be divided into smaller parts that are searched separately." A community wiki listed it as active with about 7,300 active users as of May 2026.
- **Why it fits:** The workload is proven on volunteer CPUs and GPUs, splits cleanly, and uses public photometry. Like Jukić, he already runs a BOINC project, so pitch added capacity or a paid option rather than a replacement.
- **Links:** https://asteroidsathome.net/ · https://is.cuni.cz/webapps/whois2/osoba/1271716899340262/?lang=en · ORCID 0000-0003-4914-3646
- **Public email:** Josef.Durech@mff.cuni.cz (on the Charles University faculty page)
- **Outreach angle:** "Asteroids@home already splits period searches into independent units. A Pale Blue Dot pilot could process a new batch of Gaia or survey light curves as a separately verified, citable run."

### 10. Asst. Prof. Gautam Anand: School of Materials Science and Technology, IIT (BHU) Varanasi, India
- **Title/affiliation (verified):** Assistant Professor, per the IIT (BHU) faculty page.
- **Cause:** Clean energy and environment: high-entropy alloy catalysts for hydrogen evolution (HER/OER) and wastewater remediation.
- **Active workload and tooling:** His group publishes open-source tools: GAASP (genetic-algorithm atomistic sampling) and OPERA (updated Sep 2026). He is co-author of the preprint "Diversity-Aware Genetic Sampling with Machine Learned Interatomic Potential Aided Generative Low-Energy Structure Search of Chemically Disordered Alloy" (arXiv:2612.40392, 24 Dec 2026), which uses a machine-learned potential to evaluate candidate structures of a MoNbTaVW alloy.
- **Why it fits:** Independent genetic-algorithm runs and batches of structure relaxations with a machine-learned potential are parallel and much cheaper than DFT, so they can fit 10–60 minute units. The data are simulated structures. He is early-career, which suits the non-monetary track. The caveat is that this is alloy and catalyst work rather than batteries, and I did not confirm runtimes.
- **Links:** https://www.iitbhu.ac.in/dept/mst/people/gautamanandmst · https://github.com/ganand1990/OPERA · https://github.com/ganand1990/GAASP · https://arxiv.org/abs/2612.40392
- **Public email:** gautamanand.mst@itbhu.ac.in (on the IIT (BHU) faculty page; the domain is spelled "itbhu" there)
- **Outreach angle:** "Your GAASP searches over high-entropy alloy catalysts are many independent evolutionary runs scored by a fast learned potential. We would run a large batch on donated home computers as a free pilot and return verified low-energy structures."

## Patterns and trade-offs
- **CPU-friendly vs GPU:** Ranks 1–5 are CPU docking or CPU fingerprint and ML scoring, which suits ordinary home machines and matches BOINC's CPU base. gnina (#6) gains from GPUs. The climate, fire, asteroid, and materials candidates (#7–10) are CPU ensemble or search workloads. WRF (#7) is the one most likely to break the 10–60 minute and memory limits.
- **Non-monetary vs paid track:** Andrade, Ntie-Kang, Ersilia, and Anand are the best fits for the non-monetary, citable track, because they are resource-constrained or nonprofit and work on neglected diseases or open science. Forli and Koes are better-resourced tool builders, so they are more useful as credibility and reference partners than as paying customers. A paid pilot is more plausible later, in Phase 2.
- **Existing volunteer-computing operators:** Jukić (SiDock@home), Ďurech (Asteroids@home), and van de Giesen (WCG) already have volunteer compute. They know the model, but they may see Pale Blue Dot as a competitor. Pitch extra capacity, verification, provenance, or a future paid tier. Labs that used WCG before and whose projects have ended, such as Andrade's OpenZika and Forli's OpenPandemics, may be more open to a new platform.
- **Domain mix and gaps:** The list covers neglected tropical diseases and viruses (Andrade, Jukić, Ntie-Kang), antimicrobial resistance (Ersilia), drug-discovery tooling with cancer and antiviral applications (Forli, Koes), African rainfall and climate (van de Giesen), wildfire (Williams), asteroids (Ďurech), and clean-energy catalysts (Anand). I did not find a strong, verified Alzheimer's or Parkinson's docking PI who met the compute-constrained and open-science criteria. Carlsson (Uppsala) does large docking screens for brain-related GPCR targets, but his group reports using supercomputers. Also note that CPDN's current WRF tasks run for days, so CPDN is a poor fit for short units.
