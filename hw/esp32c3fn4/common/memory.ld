/* https://documentation.espressif.com/esp32-c3_technical_reference_manual_en.pdf */
MEMORY {
    /* External: 4M */
    IFLASH    (rx) : org = 0x42000010, len = 64K - 0x10
    DFLASH    (r)  : org = 0x3C010000, len = 3M

    /* Internal SRAM1: 384K */
    RAM       (rw) : org = 0x3FC80000, len = 360K
    STACK     (rw) : org = 0x3FCDA000, len = 16K
    INT_STACK (rw) : org = 0x3FCDE000, len = 8K

    /* UART only for sim */
    UART      (rw) : org = 0x40000000, len = 4
}


