-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceEmpty1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text/replace ""}}
