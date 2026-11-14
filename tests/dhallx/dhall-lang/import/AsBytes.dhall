-- RUN: env -u DHALL_TEST_UNSET DHALL_TEST_VAR="6 * 7" HOME=%lang/tests/import/home %dhall --normalize %lang/tests/import/success/unit/AsBytesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[0x"01", 0x"23", 0x"45", 0x"67", 0x"89", 0x"ab", 0x"cd", 0x"ef"\]}}
