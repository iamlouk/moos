-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceMultipleA.dhall | FileCheck %s

-- CHECK: {{"barbazbar"}}
