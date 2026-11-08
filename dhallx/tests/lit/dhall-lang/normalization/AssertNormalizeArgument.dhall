-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/AssertNormalizeArgumentA.dhall | FileCheck %s

-- CHECK: {{assert : 2 ≡ 2}}
