# Pale Blue Dot — Legal and Policy Considerations

Not legal advice. This is the list of questions to put in front of a lawyer before money
changes hands, written in plain language so the list is cheap to act on.

## 1. Classification of crunchers

- Are running crunchers **contractors**, **donors**, or **consumers** in each operating
  country? The answer changes tax withholding, insurance, and liability entirely.
- If they are paid, does the platform owe a tax form per cruncher per year, even for small
  amounts? Batched payouts do not necessarily remove the reporting duty.
- Do local laws treat paid compute as a taxable income stream for a hobbyist?

## 2. Ownership of results

The default position this document assumes: the researcher who posts the work owns the
results, under terms displayed before the work is posted, and crunchers agree to that
assignment when they run the unit. That must be counsel-reviewed, because a cruncher's
contribution being attributable cannot become a claim of co-authorship or co-ownership by
accident.

## 3. Liability

- **Bad results.** If a researcher relies on a result and something happens, the platform is
  in the chain. Terms must disclaim warranty and set a liability cap.
- **Cruncher harm.** If a cruncher's machine overheats or a malicious job damages it, who
  pays? Sandboxing is technical mitigation, not a legal answer.
- **Third-party harm.** If a researcher's algorithm does something unauthorized on
  volunteers' machines, the platform's exposure must be addressed before launch.

## 4. Research review

A published policy on categories that are refused: weapons development, harmful biological
agents, surveillance, unauthorized access to systems, and anything that violates the terms
of a researcher's own institution. Refusals are logged and reported, per TRUST.md.

## 5. Data protection

- GDPR, CCPA, and similar regimes apply to cruncher accounts and to any data inside
  experiment inputs.
- Experiments with personal data are refused unless the researcher supplies the legal basis.
- Cruncher pseudonymous IDs must not become a path to re-identification.

## 6. Payment and money transmission

- Holding escrowed researcher funds while paying crunchers can look like money
  transmission. The structure chosen (platform as agent, marketplace, or processor) has to
  be deliberate.
- Payout rails, KYC thresholds, and sanctions screening all belong on the pre-launch list.

## 7. Open-source licensing

- The client, the runner, and the algorithms should carry clear licenses.
- The protocol should be published, so researchers can see exactly what runs on volunteers'
  machines. Trust is a legal posture as much as a technical one.

## 8. Pre-launch checklist

- [ ] Terms of service for crunchers, including ownership assignment.
- [ ] Terms of service for researchers, including escrow, refund, and result ownership.
- [ ] Privacy policy covering account data, device data, and experiment data.
- [ ] Liability cap and warranty disclaimer reviewed by counsel.
- [ ] Research review policy published.
- [ ] Payment provider and structure chosen.
- [ ] Entity formed before the first dollar moves.
