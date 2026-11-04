# Pale Blue Dot — Economics

The ugly arithmetic. If this page is wrong, the project is a charitity with extra steps,
so it is better to be wrong in public now than wrong in production later.

## 1. The unit of value

Everything is denominated in **compute-hours**: one machine running the researcher's
algorithm flat out for one hour.

- A mid-range desktop GPU: roughly 200-350 W at the wall.
- A gaming GPU under load: 300-450 W.
- An idle laptop doing nothing special: 15-40 W.

At a United States average of about $0.17 per kWh:

| Machine | Draw | Cost per hour | Cost per 100 hours |
|---|---|---|---|
| Gaming desktop | 350 W | $0.06 | $6.00 |
| Mid-range desktop | 250 W | $0.043 | $4.25 |
| Laptop | 30 W | $0.005 | $0.51 |

**The floor is the electricity bill.** No cruncher should ever be paid less than their
marginal power cost, or the honest answer to "should I join" is no. That is a hard rule,
not a target, because a platform that pays below power cost is recruiting people to lose
money quietly.

## 2. What a researcher has to be willing to pay

For the deal to beat the alternative, compute through Pale Blue Dot has to be cheaper than
the research company's own options: an on-premise cluster, a cloud GPU rental, or buying
hardware. Cloud GPU rental runs from roughly $0.30 to $2.00+ per GPU-hour depending on the
card and the contract. A distributed network paying at or slightly below that, while
compensating crunchers above their power cost, has a real window to live in — roughly
$0.10 to $0.30 per compute-hour.

That window is narrow. It is the whole business.

## 3. The verification tax

Every work unit is recomputed by a second machine (see TRUST.md). That means the platform
pays for 200 hours of compute to deliver 100 hours of verified work — or, if verification
is sampled rather than universal, somewhere between 100 and 200.

- Universal duplication: cost per verified hour doubles.
- Sampled verification (say 10-30%): cost rises 10-30% with a small risk of undetected
  bad results.

Recommended start: **duplicate 100% of units until trust is established, then move to
sampled verification with a reputation model.** Budget the first release at 2x.

## 4. The platform's cut

The platform must survive on a visible margin. A candidate model:

- Researcher pays the posted rate per verified compute-hour.
- Cruncher receives 80-90% of that, split between the computing machine and the verifying
  machine.
- The platform keeps 10-20% to run matching, verification, fraud detection, support, and
  payment processing.

Payout processing is not free: card and bank rails typically take 2-3% plus a fixed fee, so
micro-payouts must be **batched**. Paying someone $0.40 weekly costs more than the payment.

## 5. The micro-payout problem

Pennies per hour means a typical cruncher earns small change per day. Three consequences:

1. Payouts must aggregate weekly or monthly, never per unit.
2. Crunchers must be able to convert credits to **donations to the research itself** or to a
   charity, which avoids the payout fee entirely and is likely the most popular option.
3. A minimum payout threshold must exist, and the balance must never expire silently.

## 6. Where the money actually breaks

- **The free-launch plan.** Launching with no payments builds a crowd whose loyalty is to
  free, not to the platform. When payment arrives, the crowd does not grow the paying side;
  the researchers still have to be sold on it separately, and they were never being sold
  during the free phase. Preferred approach: launch free for crunchers *and* run a paid
  pilot with one researcher in parallel, so the paying side exists from day one.
- **Cold start.** No researchers means no work; no crunchers means no researchers. One side
  must be subsidised. Subsidising crunchers is the cheaper side for a single pilot.
- **Verification of garbage.** Two identical bad results look like agreement if the
  algorithm is wrong, not the machine. Output sanity checks on the researcher's side are
  mandatory.
- **Demand lumpiness.** Research compute is bursty; the network needs enough crunchers that
  a spike does not starve the queue.

## 7. What would make this fail monetarily

Written down so it can be checked against reality later:

1. Cloud GPU prices fall far enough that renting a cluster beats a distributed network on
   both cost and friction.
2. Researchers insist on hardware they control, for confidentiality or regulatory reasons.
3. Verification overhead pushes the effective price above cloud.
4. Payout friction eats the cruncher's earning, so participation is only ever free.
5. The network never reaches enough scale to attract a second researcher.

Any one of these can be fatal. Two of them together almost certainly are.

## 8. The honest summary

The moral case is easy: people get to point their machines at the research they care about.
The economic case is a narrow arbitrage between cloud GPU pricing and household electricity
prices, taxed by verification and payout costs. It can work. It is not a printing press,
and the first version must be small enough that being wrong costs a few thousand dollars,
not a few million.
