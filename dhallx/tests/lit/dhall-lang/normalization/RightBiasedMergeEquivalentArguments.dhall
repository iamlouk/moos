-- XFAIL: *
-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RightBiasedMergeEquivalentArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : [{] a : Bool [}] -> x}}
