-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalShowOneA.dhall | FileCheck %s

-- CHECK: {{"1"}}
