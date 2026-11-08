-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalIsZeroOneA.dhall | FileCheck %s

-- CHECK: {{False}}
