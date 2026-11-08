-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListBuildA.dhall | FileCheck %s

-- CHECK: {{List/build}}
