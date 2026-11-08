-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListLastTwoA.dhall | FileCheck %s

-- CHECK: {{Some 2}}
