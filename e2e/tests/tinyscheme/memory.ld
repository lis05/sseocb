MEMORY
{
    FLASH     (rx)  : org = 0x00100000, len = 256K
    RAM       (rwx) : org = 0x00200000, len = 128K
    STACK     (rw)  : org = 0x00300000, len = 4K


    INT_STACK (rw)  : org = 0x00400000, len = 1K
    UART      (rw)  : org = 0x40000000, len = 4
}
