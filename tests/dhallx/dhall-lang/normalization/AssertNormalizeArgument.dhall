-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/AssertNormalizeArgumentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{assert : 2 ≡ 2}}
