-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalBuildA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural/build}}
