-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceEmpty2A.dhall | FileCheck %s

-- CHECK: {{\\replacement : Text -> Text/replace "" replacement}}
