-- RUN: %dhall --normalize %lang/tests/normalization/success/regression/NaturalFoldExtraArgA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{False}}
