-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceNormalizationA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"ác"}}
