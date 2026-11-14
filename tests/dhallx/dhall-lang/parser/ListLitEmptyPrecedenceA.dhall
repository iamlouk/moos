-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitEmptyPrecedenceA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[\] : List List T U}}
