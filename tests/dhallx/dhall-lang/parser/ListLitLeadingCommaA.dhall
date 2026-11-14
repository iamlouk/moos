-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitLeadingCommaA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[x, y\]}}
