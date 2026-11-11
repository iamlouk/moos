-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListLastA.dhall | FileCheck %s

-- CHECK: {{List/last}}
