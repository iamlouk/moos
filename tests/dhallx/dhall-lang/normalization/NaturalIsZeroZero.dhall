-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalIsZeroZeroA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{True}}
