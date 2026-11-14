-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/unicodePathsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\./families/禺\.dhall}}
