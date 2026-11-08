-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithOnOptionalSomeA.dhall | FileCheck %s

-- CHECK: {{Some 1}}
