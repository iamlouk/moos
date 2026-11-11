-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListNormalizeElementsA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> \[x\]}}
