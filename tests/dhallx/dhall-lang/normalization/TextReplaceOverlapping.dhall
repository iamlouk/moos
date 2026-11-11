-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceOverlappingA.dhall | FileCheck %s

-- CHECK: {{"bba"}}
