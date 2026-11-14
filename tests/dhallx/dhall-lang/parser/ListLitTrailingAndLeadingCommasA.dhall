-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitTrailingAndLeadingCommasA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[x, y\]}}
