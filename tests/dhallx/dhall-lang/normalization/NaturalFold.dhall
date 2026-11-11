-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalFoldA.dhall | FileCheck %s

-- CHECK: {{Natural/fold}}
