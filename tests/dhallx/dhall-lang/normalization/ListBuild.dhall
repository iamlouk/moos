-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListBuildA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List/build}}
