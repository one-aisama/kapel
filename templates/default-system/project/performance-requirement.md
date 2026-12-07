# Sample requirement on performance

This is a sample, not a requirement of the project.

## What

The page list answers within 300 ms for 95 percent of 1000 calls.

## Check

Test: a timed loop of 1000 calls that fails when more than 5 percent of them take longer than 300 ms.
