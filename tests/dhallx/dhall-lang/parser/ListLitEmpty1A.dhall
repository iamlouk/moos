-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitEmpty1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[\] : List List T}}
