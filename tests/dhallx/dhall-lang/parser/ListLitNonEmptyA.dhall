-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitNonEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[x, y\]}}
