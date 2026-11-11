-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListHeadTwoA.dhall | FileCheck %s

-- CHECK: {{Some 1}}
