-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceAbstractHaystackA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Text -> \\y : Text -> Text/replace "a" "-\$[{]x[}]-" "_a_\$[{]y[}]_a_"}}
