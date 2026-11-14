-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceEmpty2A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\replacement : Text -> Text/replace "" replacement}}
