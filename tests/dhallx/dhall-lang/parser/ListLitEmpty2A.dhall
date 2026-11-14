-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitEmpty2A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[\] : List T}}
