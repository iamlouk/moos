-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceEmpty1A.dhall | FileCheck %s

-- CHECK: {{Text/replace ""}}
