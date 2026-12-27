"""Pale Blue Dot Phase 1 coordinator.

A small HTTP service that leases work units to volunteer devices, requires
two independent SHA-256 matches before a unit is verified, and appends
verified results to a durable ledger. This is the Railway footprint.
The stock BOINC harness in this directory remains the Phase 0.5 proof.
"""
