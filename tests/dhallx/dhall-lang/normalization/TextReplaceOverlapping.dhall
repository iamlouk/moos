-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceOverlappingA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"bba"}}
