-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceNormalizationA.dhall | FileCheck %s

-- CHECK: {{"ác"}}
