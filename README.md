# Pale Blue Dot

A marketplace that connects research with the computers of ordinary people.

Pale Blue Dot is a distributed computing platform where a research group posts an
experiment, the public's computers and phones each crunch a small slice of the data for
ten minutes to an hour, hand the result back, and pick up the next slice. Repeat until
some machine somewhere finds the answer hiding in the billions.

The job of Pale Blue Dot is to be the connection: researchers on one side, the world's
idle processors on the other.

---

## Why

The crunching technology already works. BOINC has been running donated cycles since 2002,
Folding@home has published hundreds of papers using cycles from strangers' machines, and
Rosetta@home has done real work on Alzheimer's and Parkinson's. What none of them ever
became is a *community* with an economy.

The problem Pale Blue Dot solves is not "can computers do this" — it is:

1. **There aren't enough computers.** Research groups cannot buy or rent the compute they
   need for the big search spaces. The public already owns vastly more of it than any lab.
2. **The public has no reason to give it.** Crunching costs electricity, wear, and heat.
   Donated goodwill runs out. A real payout makes participation sustainable and lets a
   person choose the research they care about.
3. **Nobody connects the two well.** A person who has a relative dying of lung cancer
   should be able to point their GPU at lung cancer research that afternoon, and be paid
   for it.

## How it works

**For researchers**

1. Build the algorithm for the experiment.
2. Fund an escrow account with credits. *No funds, no job posting.*
3. Publish the job: the algorithm, the work unit size, the payout rate per verified unit,
   and what happens to the results.

**For participants**

1. Pick research by cause, field, or payout rate.
2. The client pulls a work unit, crunches it for ten minutes to an hour, and returns it.
3. Verified units pay out to the participant's balance — pennies per hour at first, scaled
   by how fast the machine is.
4. Next unit, next unit, until the answer turns up.

**Verification**

Every returned result is checked before it is paid. The standard approach is redundant
computing: a second machine crunches the same unit and the two must agree. That is what
keeps the ledger honest — nobody is paid for garbage, and no paper gets published on
faked numbers. Verification has a real cost, and it is part of the economics, not an
afterthought.

## Economics, honestly

- **Payouts are small.** A typical machine at typical electricity prices earns in the
  pennies per hour. This is a split of the electricity bill, not an income. Anyone
  marketing it as passive income is lying.
- **Escrow protects the crowd.** Researchers pay up front into escrow. The platform never
  runs on the promise of future payment.
- **Small buyers must be supported.** Credit packs let a hobbyist or a small lab buy in
  without a corporate contract, and let a participant's earnings stay fluid.
- **Verification is a tax on every job.** Duplicate work means a job costs more than the
  raw compute it represents. That has to be priced in from the beginning.
- **Transparency is the product.** The payout rate, the research, and the results are
  visible. Trust is why a person runs a stranger's code on their own machine.

## Launch model: free first, then paid

The original plan is deliberately staged:

**Stage 1 — hearts, not wallets.** Launch like BOINC: nobody is paid, people donate
computer time because they genuinely want a cure found. This builds the crowd, the
client software, and the credibility.

**Stage 2 — the network becomes valuable.** Once there are hundreds of millions of users
donating cycles, the researchers notice: *this crowd is large enough to matter, and we can
get more of it if we pay.* Then the paying side switches on.

**The trap to avoid.** Free users are weak leverage. A donor cannot credibly threaten to
leave over pennies, so "we have millions of users" does not by itself make a research
company open its wallet. Escrow and the paid tier must be designed and built from day
one, even if the launch rate is zero — otherwise we build the crowd and discover nobody
is holding a wallet.

## History

This idea has been carried for about twenty years.

An earlier attempt was made with three collaborators — **David**, **Gabriel**, and
**Teddy**. They loved the idea. They met in the garage for several weeks and talked it
through. The plan did not work out because they all had jobs and were not willing to
leave them and commit. The project was shelved.

The idea survived. The shelf was never a failure — it was unfinished. What stopped it the
first time was not the code. It was commitment.

## First milestone

Not the network, not the marketplace, not a million users.

**One page, one researcher, one experiment, one published result.**

1. Write the one-page deal: what a researcher posts, what a cruncher is paid, who
   verifies, and who owns the findings.
2. Take it to one lab. If one says yes, Pale Blue Dot has started.
3. If ten say no, the reasons *are* the product research, and it cost nothing.

The first win is small and real. The famous one — the cure that makes the whole world
want in — is what the small one makes possible.

## Status

Concept and design. No code yet.

- [ ] One-page researcher agreement
- [ ] Client prototype: pull unit, crunch, return result
- [ ] Verification design (redundant computing)
- [ ] Escrow and payout ledger
- [ ] First research partner

## Naming

The name comes from the Voyager 1 photograph and Carl Sagan's reflection on it: a
pale blue dot, every person who ever lived, contained in a single pixel of light. The
server this project lives on carries the same name.

Everything that has ever been done was done by people on that dot, pooling what little
each of them had.
