-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListFoldA.dhall | FileCheck %s

-- CHECK: {{List/fold}}
