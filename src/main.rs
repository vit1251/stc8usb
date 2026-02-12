
use clap::Parser;
use std::path::PathBuf;
use hidapi::{HidApi, HidDevice};
use std::fs;
use std::io::Read;

#[derive(Parser, Debug)]
#[command(author, version, about = "Minimal command line interface for stc8usb")]
struct Args {
    /// trim IRC to frequency in Hz
    #[arg(short, long)]
    trim: Option<u32>,

    /// perform chip erase (implied with -f)
    #[arg(short, long)]
    erase: bool,

    /// write BIN file to flash
    #[arg(short, long, value_name = "FILE")]
    flash: Option<PathBuf>,
}

const STC_VID: u16 = 0x34bf;
const STC_PID: u16 = 0x1001;

const STC_TX_CODE: u8 = 0x6a;
const STC_HID_SIZE: usize = 64;
const STC_PAGE_SIZE: usize = 128;
const STC_PREFIX: u8 = 0x46;
const STC_SUFFIX: u8 = 0x16;
const STC_BREAK: u8 = 0x5a;

const STC_TIMEOUT: i32 = 5 * 1000;

const STC_CMD_INIT: u8       = 0x00;
const STC_CMD_BAUD_SET: u8   = 0x01;
const STC_CMD_BAUD_CHECK: u8 = 0x05;
const STC_CMD_ERASE: u8      = 0x03;
const STC_CMD_OPTIONS: u8    = 0x04;
const STC_CMD_WRITE: u8      = 0x32;
const STC_CMD_WRITE_CONT: u8 = 0x02;
const STC_CMD_EXIT: u8       = 0xff;

pub const STC_BLOCK_OPTIONS1: [u8; 24] = [
    0xFF, 0xFF, 0xFF, 0x00, 0xFF, 0xFF, 0x00, 0xFF,
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0xFF,
];

pub const STC_BLOCK_OPTIONS2: [u8; 9] = [
    0xFF, 0xFF, 0xFF, 0xFF, 0x3E, 0xBF, 0xAF, 0xF7, 0xFE,
];

pub struct Programmer {
    pub chipname: String,                   // Название чипа
    pub chipversion: u8,                    // Оригианльный код версии чипа
    pub chipver: String,                    // Разобранная версия чипа
    pub fosc: u32,                          // Частота внутреннего генератора (Hz)
    pub foscstr: String,                    // Строковое представление предыдущего
    pub flash_size: usize,                  // Размер доступной памяти у чипа (ROM)
    device: HidDevice,
}

#[derive(Debug)]
pub enum ProgrammerError {
    ReadError,                  // Ошибка чтения
    WriteError,                 // Ошибка записи
    NoResponse,                 // BSL не отвечает (мертвый чип?)
    InvalidDataFormat,          // Нарушение протокола (свежая версия?)
    InvalidPacketSize,          // Ошибка данных
    UnknownDevice(u16),         // Неподдерживаемый чип
    EraseFailed,                // Невозможно стереть чип (защита от стирания?)
    NotEnoughMemory,            // Нет столько памяти в микроконтроллере
    FlashError(u16),            // Ошибка записи прошивки по адресу
    UnsupportedFrequency,       // Неподдерживаемая частота
    WriteOptionsFailed,         // Ошибка установки опций
}

// ===================================================================================
// Device Dictionary
// ===================================================================================

#[derive(Debug, Clone)]
pub struct StcDevice {
    pub name: &'static str,              // Используем &'static str для константных строк
    pub id: u16,
    pub flash_size: usize,
}

// Создаем константный массив (доступен во время компиляции)
pub const STC_DEVICES: [StcDevice; 5] = [
    StcDevice { name: "STC8H8K16U", id: 0xF781, flash_size: 16384 },
    StcDevice { name: "STC8H8K32U", id: 0xF782, flash_size: 32768 },
    StcDevice { name: "STC8H8K60U", id: 0xF783, flash_size: 61440 },
    StcDevice { name: "STC8H8K64U", id: 0xF784, flash_size: 65024 },
    StcDevice { name: "STC8H8K48U", id: 0xF785, flash_size: 49152 },
];

// Пример поиска устройства по ID (аналог поиска в списке Python)
pub fn find_device_by_id(id: u16) -> Option<&'static StcDevice> {
    STC_DEVICES.iter().find(|dev| dev.id == id)
}

// ===================================================================================
// Device Dictionary
// ===================================================================================

#[derive(Debug, Clone)]
pub struct StcFreq {
    pub freq: u32,
    pub trim: [u8; 3], // Массив из 3 байт фиксированного размера
}

pub const STC_FREQUENCIES: [StcFreq; 28] = [
    StcFreq { freq: 250_000,   trim: [0x48, 0x20, 96] },
    StcFreq { freq: 500_000,   trim: [0x48, 0x20, 48] },
    StcFreq { freq: 1_000_000, trim: [0x48, 0x20, 24] },
    StcFreq { freq: 2_000_000, trim: [0x48, 0x20, 12] },
    StcFreq { freq: 3_000_000, trim: [0x48, 0x20, 8] },
    StcFreq { freq: 4_000_000, trim: [0x48, 0x20, 6] },
    StcFreq { freq: 5_000_000, trim: [0x73, 0x30, 8] },
    StcFreq { freq: 6_000_000, trim: [0x48, 0x20, 4] },
    StcFreq { freq: 8_000_000, trim: [0x48, 0x20, 3] },
    StcFreq { freq: 10_000_000, trim: [0x73, 0x30, 4] },
    StcFreq { freq: 12_000_000, trim: [0x48, 0x20, 2] },
    StcFreq { freq: 16_000_000, trim: [0xC6, 0x30, 3] },
    StcFreq { freq: 20_000_000, trim: [0x73, 0x30, 2] },
    StcFreq { freq: 24_000_000, trim: [0x48, 0x20, 1] },
    StcFreq { freq: 27_000_000, trim: [0x7A, 0x20, 1] },
    StcFreq { freq: 30_000_000, trim: [0xB1, 0x20, 1] },
    StcFreq { freq: 35_000_000, trim: [0x44, 0x30, 1] },
    StcFreq { freq: 40_000_000, trim: [0x73, 0x30, 1] },
    StcFreq { freq: 48_000_000, trim: [0xC6, 0x30, 1] },
    // Специальные частоты (UART friendly)
    StcFreq { freq: 1_382_400,  trim: [0x28, 0x20, 16] },
    StcFreq { freq: 2_764_800,  trim: [0x28, 0x20, 8] },
    StcFreq { freq: 5_529_600,  trim: [0x28, 0x20, 4] },
    StcFreq { freq: 11_059_200, trim: [0x28, 0x20, 2] },
    StcFreq { freq: 18_432_000, trim: [0x56, 0x30, 2] },
    StcFreq { freq: 22_118_400, trim: [0x28, 0x20, 1] },
    StcFreq { freq: 33_177_600, trim: [0xE9, 0x20, 1] },
    StcFreq { freq: 36_864_000, trim: [0x56, 0x30, 1] },
    StcFreq { freq: 44_236_800, trim: [0x9F, 0x30, 1] },
];

pub fn find_trim(target_freq: u32) -> Option<&'static [u8; 3]> {
    STC_FREQUENCIES
        .iter()
        .find(|f| f.freq == target_freq)
        .map(|f| &f.trim)
}

fn paddata(data: Vec<u8>, pagesize: usize, filler: u8) -> Vec<u8> {
    let remainder = data.len() % pagesize;
    if remainder > 0 {
        let padding_len = pagesize - remainder;
        let mut data = data.clone();
        data.resize(data.len() + padding_len, filler);
        data
    } else {
        data
    }
}

impl Programmer {

    pub fn new() -> Self {
        let api = HidApi::new().expect("не удалось инициализировать HIDAPI");
        let device = api.open(STC_VID, STC_PID).expect("не удалось найти STC ISP");
        //println!("device = {:?}", device);
        Programmer {
            chipname: "".into(),
            chipversion: 0,
            chipver: "".into(),
            fosc: 0,
            foscstr: "".into(),
            flash_size: 0,
            device,
        }
    }

    fn transmit(&mut self, data: &[u8]) -> Result<usize, ProgrammerError> {
        // 1. Вычисляем размер: len + 6
        let size = (data.len() + 6) as u16;

        // 2. Считаем parity (контрольную сумму)
        // STC_TX_CODE + (size >> 8) + (size & 0xff) + sum(data)
        let mut parity: u16 = STC_TX_CODE as u16;
        parity += size >> 8;
        parity += size & 0xFF;
        for &x in data {
            parity += x as u16;
        }

        // 3. Формируем блок
        let mut block = Vec::new();
        block.push(STC_PREFIX);
        block.push(STC_PREFIX ^ 0xFF);
        block.push(STC_TX_CODE);
        block.extend_from_slice(&size.to_be_bytes());                 // Size (2 байта)
        block.extend_from_slice(data);                                // Сами данные
        block.extend_from_slice(&parity.to_be_bytes());               // Parity (2 байта)
        block.push(STC_SUFFIX);

        // 4. Паддинг (заполнение до STC_HID_SIZE нулевыми байтами)
        let block = paddata(block, STC_HID_SIZE, 0x00);

        // 5. Запись в устройство
        self.device
            .write(&block)
            .map_err(|_| ProgrammerError::WriteError)
    }

    fn receive(&mut self) -> Result<Vec<u8>, ProgrammerError> {
        // 1. Читаем данные из устройства
        let mut reply = vec![0u8; STC_HID_SIZE];
        self.device
            .read_timeout(&mut reply, STC_TIMEOUT)
            .map_err(|_| ProgrammerError::ReadError)?;

        // 2. Проверка длины (len() в Python)
        if reply.len() != STC_HID_SIZE {
            return Err(ProgrammerError::NoResponse);
        }

        // 3. Извлекаем size: reply[3:5] -> u16 big-endian
        let size_bytes: [u8; 2] = reply[3..5]
            .try_into()
            .map_err(|_| ProgrammerError::InvalidDataFormat)?;

        let size = u16::from_be_bytes(size_bytes) as usize;

        // 4. Срез данных: reply[5:size-1]
        // Проверяем границы, чтобы не было паники при некорректном size
        if size > 0 && size - 1 <= reply.len() && 5 <= size - 1 {
            Ok(reply[5..size - 1].to_vec())
        } else {
            Err(ProgrammerError::InvalidPacketSize)
        }
    }



    pub fn connect(&mut self) -> Result<(), ProgrammerError> {
        self.transmit(&[STC_CMD_INIT])?;
        let reply = self.receive()?;
        // Получаем идентификатор чипа (chip ID)
        let chipid = u16::from_be_bytes(reply[20..22]
            .try_into()
            .map_err(|_| ProgrammerError::InvalidDataFormat)?
        );
//        println!("debug: chipid = {}", chipid);
        // Находим чип в реестре известных чипов
        let device_info: &'static StcDevice = find_device_by_id(chipid)
            .ok_or_else(|| ProgrammerError::UnknownDevice(chipid))?;
//        println!("device = {:?}", device_info);
        self.chipname = device_info.name.into();
        self.flash_size = device_info.flash_size;
        // Извлекаем версию чипа
        let version_byte = reply[17];
        let sub_version = reply[22];
        let stepping_byte = reply[18];
        self.chipversion = version_byte;
        self.chipver = format!("{}.{}.{}{}",
            version_byte >> 4,
            version_byte & 0x0F,
            sub_version & 0x0F,
            stepping_byte as char
        );
        // Извлекаем частоту генератора
        let fosc_bytes: [u8; 4] = reply[1..5]
            .try_into()
            .map_err(|_| ProgrammerError::InvalidDataFormat)?;
        self.fosc = u32::from_be_bytes(fosc_bytes);
        if self.fosc == 0xFFFFFFFF {
            self.foscstr = String::from("untrimmed frequency");
        } else {
            self.foscstr = format!("{} Hz", self.fosc);
        }

        // Подстраиваем скорость передачи (dummy)
        self.transmit(&[STC_CMD_BAUD_SET, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80])?;
        self.receive()?;
        self.transmit(&[STC_CMD_BAUD_CHECK, 0x00, 0x00, 0x5a, 0xa5])?;
        self.receive()?;

        Ok(())
    }

    pub fn erase(&mut self) -> Result<(), ProgrammerError> {
        // 1. Отправка команды стирания
        self.transmit(&[STC_CMD_ERASE, 0, 0, STC_BREAK, STC_BREAK ^ 0xff])?;
        // 2. Получение ответа
        let reply = self.receive()?;
        // 3. Проверка ответа (аналог reply[0] != STC_CMD_ERASE)
        if reply.is_empty() || reply[0] != STC_CMD_ERASE {
            return Err(ProgrammerError::EraseFailed);
        }
        Ok(())
    }

    pub fn writeflash(&mut self, addr: u16, data: &[u8]) -> Result<(), ProgrammerError> {
        // 1. Дополняем данные до размера страницы
        let data = paddata(data.to_vec(), STC_PAGE_SIZE, 0xFF);
        let size = data.len();

        // 2. Проверка границ (flash_size должен быть в вашей структуре)
        if size > (self.flash_size - addr as usize) {
            return Err(ProgrammerError::NotEnoughMemory);
        }

        // 3. Начальная команда (первый блок — WRITE, остальные — WRITE_CONT)
        let mut cmd = STC_CMD_WRITE;

        // 4. Итерируемся по кускам (chunks) размером в STC_PAGE_SIZE
        let mut addr = addr;
        for block in data.chunks(STC_PAGE_SIZE) {
            let mut packet = Vec::new();
            // Формируем пакет
            packet.push(cmd);
            packet.extend_from_slice(&addr.to_be_bytes()); // Адрес (2 байта)
            packet.push(STC_BREAK);
            packet.push(STC_BREAK ^ 0xFF);
            packet.extend_from_slice(block); // Данные страницы
            // Отправка и ожидание ответа
            self.transmit(&packet)?;
            let reply = self.receive()?;
            // Проверка ответа: должен быть STC_CMD_WRITE_CONT (0x02 обычно)
            if reply.is_empty() || reply[0] != STC_CMD_WRITE_CONT {
                return Err(ProgrammerError::FlashError(addr));
            }
            // Обновляем состояние для следующей итерации
            cmd = STC_CMD_WRITE_CONT;
            addr += block.len() as u16;
        }

        Ok(())
    }

    pub fn setfreq(&mut self, freq: u32) -> Result<(), ProgrammerError> {

        // 1. Ищем настройки trim для указанной частоты
        let trim = find_trim(freq)
            .ok_or(ProgrammerError::UnsupportedFrequency)?;

        // 2. Формируем пакет данных
        let mut block = Vec::new();
        block.push(STC_CMD_OPTIONS);
        block.push(0);
        block.push(0);
        block.push(STC_BREAK);
        block.push(STC_BREAK ^ 0xFF);
        block.extend_from_slice(&STC_BLOCK_OPTIONS1); // Первый блок опций
        block.extend_from_slice(&freq.to_be_bytes()); // Частота (4 байта, Big Endian)
        block.extend_from_slice(trim);                // Найденный trim (3 байта)
        block.extend_from_slice(&STC_BLOCK_OPTIONS2); // Второй блок опций

        // 3. Отправка и проверка ответа
        self.transmit(&block)?;
        let reply = self.receive()?;
        if reply.is_empty() || reply[0] != STC_CMD_OPTIONS {
            return Err(ProgrammerError::WriteOptionsFailed);
        }

        Ok(())
    }

    pub fn disconnect(&mut self) -> Result<(), ProgrammerError> {
        self.transmit(&[STC_CMD_EXIT])?;
        Ok(())
    }

}

fn main() {
    let args = Args::parse();
    let mut isp = Programmer::new();

    // Connect to and identify MCU
    println!("Connecting to MCU via USB ...");
    isp.connect().unwrap();
    println!("SUCCESS: Found {} v{} @ {}.", isp.chipname, isp.chipver, isp.foscstr);

    // Perform chip erase
    if args.erase || args.flash.is_some() || args.trim.is_some() {
        println!("Performing chip erase ...");
        isp.erase().unwrap();
        println!("SUCCESS: Chip is erased.");
    }

    // Flash binary file
    if let Some(flash_path) = &args.flash {
        println!("Flashing {} to {} ...", flash_path.display(), isp.chipname);

        // 1. Читаем файл целиком в вектор
        let mut f = fs::File::open(flash_path).unwrap();
        let mut data = Vec::new();
        f.read_to_end(&mut data).unwrap();

        // 2. Вызываем метод записи (0 — начальный адрес)
        let data_len = data.len();
        isp.writeflash(0, &data).unwrap();
        println!("SUCCESS: {} bytes written.", data_len);
    }

    // Set frequency
    if let Some(trim) = args.trim {
        println!("Setting frequency ...");
        isp.setfreq(trim).unwrap();
        println!("SUCCESS: Frequency set to {} Hz.", trim);
    }

    // Close connection
    isp.disconnect().unwrap();

    println!("DONE.");
}
