MEMORY
{
    FLASH     (rx)  : org = 0x00100000, len = 512K
    RAM       (rwx) : org = 0x00200000, len = 256K
    STACK     (rw)  : org = 0x00300000, len = 16K
    INT_STACK (rw)  : org = 0x00400000, len = 2K
    UART      (rw)  : org = 0x40000000, len = 4
}
