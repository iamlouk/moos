-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceSimpleA.dhall | FileCheck %s

-- CHECK: {{"bar"}}
