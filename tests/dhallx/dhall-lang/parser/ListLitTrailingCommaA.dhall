-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitTrailingCommaA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[x, y\]}}
