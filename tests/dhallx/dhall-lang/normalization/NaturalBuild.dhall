-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalBuildA.dhall | FileCheck %s

-- CHECK: {{Natural/build}}
