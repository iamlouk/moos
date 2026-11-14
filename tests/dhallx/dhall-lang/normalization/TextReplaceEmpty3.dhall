-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceEmpty3A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\replacement : Text -> \\haystack : Text -> haystack}}
