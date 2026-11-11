-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListHeadA.dhall | FileCheck %s

-- CHECK: {{List/head}}
